// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import CloudKit
import Foundation
import PigeonClientSDK

/// Sealed history in the private CloudKit database of the signed-in iCloud
/// user. iCloud gets sealed entries, their names, and the id of the key that
/// opens each, never a key or readable text.
///
/// Nothing syncs by itself. Call `MessagingClient.syncHistory` after you open
/// the client, when `isHistoryChange` recognizes a push, and after you recorded
/// something.
public actor CloudHistoryStore {
  private let database: any CloudDatabase
  private let container: String
  let zone: CKRecordZone.ID
  /// Apart from the entries, so that emptying those leaves a recovery key
  /// working, and so that reading every copy stays one small request.
  let recoveryZone: CKRecordZone.ID
  private let subscriptionID: String
  private let now: @Sendable () -> Date
  /// The iCloud user the client last asked about. Nothing is written for
  /// another one.
  private var user: String?
  private var pausedUntil: Date?

  /// `container` is a CloudKit container of the app's, such as
  /// `iCloud.com.example.messages`. `account` names the app's own account, so
  /// two of them on one Apple Account stay apart. It is hashed, not sent.
  public init(container: String, account: String) {
    self.init(
      container: container, account: account,
      database: PrivateCloudDatabase(container: container), now: Date.init)
  }

  init(
    container: String, account: String, database: any CloudDatabase,
    now: @escaping @Sendable () -> Date
  ) {
    let tag = HistoryScope.tag(of: account)
    self.container = container
    self.database = database
    self.now = now
    zone = CKRecordZone.ID(zoneName: "pigeon-history-\(tag)")
    recoveryZone = CKRecordZone.ID(zoneName: "pigeon-history-recovery-\(tag)")
    subscriptionID = "pigeon-history-\(tag)"
  }

  /// Asks iCloud for a silent push when another device changes the history. It
  /// needs `registerForRemoteNotifications` and the background mode "Remote
  /// notifications". Asking again does nothing.
  public func watchForChanges() async throws {
    let subscription = CKDatabaseSubscription(subscriptionID: subscriptionID)
    subscription.recordType = CloudRecord.entryType
    let silent = CKSubscription.NotificationInfo()
    silent.shouldSendContentAvailable = true
    subscription.notificationInfo = silent
    try await ask { try await $0.subscribe(subscription) }
  }

  /// Whether a remote notification says that the history changed. The system
  /// may drop such a push, so sync at every launch too.
  nonisolated public func isHistoryChange(_ userInfo: [AnyHashable: Any]) -> Bool {
    CKNotification(fromRemoteNotificationDictionary: userInfo)?.subscriptionID == subscriptionID
  }
}

extension CloudHistoryStore: HistoryStore {
  public func owner() async throws -> Data {
    user = nil
    let name = try await signedInUser()
    user = name
    return Data("\(container)\n\(name)".utf8)
  }

  /// Makes the zones again after the user deleted them or reset their encrypted
  /// data. Apple's guide asks for a new zone in both cases.
  public func restore() async throws {
    try await restore(zone)
    try await restore(recoveryZone)
  }

  private func restore(_ zone: CKRecordZone.ID) async throws {
    do {
      _ = try await page(of: zone, since: nil, limit: 1)
    } catch CloudFailure.erased {
      try await ask { try await $0.create(zone) }
    } catch CloudFailure.reset {
      try await replace(zone)
    } catch CloudFailure.noZone {
      return
    } catch {
      throw CloudFailure(error).storeError
    }
  }

  public func put(entries: [HistoryEntry]) async throws {
    try await save(entries.map { CloudRecord.record(of: $0, in: zone) }, in: zone)
  }

  public func remove(names: [Data]) async throws {
    try await delete(names.map { CloudRecord.entryID($0, in: zone) })
  }

  /// A cursor is empty until iCloud has given one, so a zone that is made
  /// later is read from its start.
  public func changes(since: Data?) async throws -> HistoryChanges {
    let since = since.flatMap { $0.isEmpty ? nil : $0 }
    do {
      let page: CloudPage
      do {
        page = try await self.page(of: zone, since: since, limit: CloudLimits.page)
      } catch CloudFailure.tokenExpired {
        page = try await self.page(of: zone, since: nil, limit: CloudLimits.page)
      }
      return HistoryChanges(
        entries: page.records.compactMap(CloudRecord.entry), cursor: page.token, more: page.more)
    } catch CloudFailure.noZone {
      return HistoryChanges(entries: [], cursor: Data(), more: false)
    } catch {
      throw CloudFailure(error).storeError
    }
  }

  public func putMedia(id: Data, sealed: Data) async throws {
    let file = URL.temporaryDirectory.appending(path: "pigeon-history-\(UUID().uuidString)")
    try Self.unavailable {
      try sealed.write(to: file, options: .completeFileProtectionUntilFirstUserAuthentication)
    }
    defer { try? FileManager.default.removeItem(at: file) }
    try await save([CloudRecord.record(ofMedia: id, at: file, in: zone)], in: zone)
  }

  public func media(id: Data) async throws -> Data? {
    do {
      let recordID = CloudRecord.mediaID(id, in: zone)
      let record = try await call { try await $0.record(recordID) }
      return try Self.unavailable { try CloudRecord.media(in: record) }
    } catch CloudFailure.unknownItem, CloudFailure.noZone {
      return nil
    } catch {
      throw CloudFailure(error).storeError
    }
  }

  public func removeMedia(ids: [Data]) async throws {
    try await delete(ids.map { CloudRecord.mediaID($0, in: zone) })
  }

  public func clear() async throws {
    try await checkUser()
    try await replace(zone)
  }

  public func recoveryCopies() async throws -> [RecoveryCopy] {
    var copies: [RecoveryCopy] = []
    var since: Data?
    var more = true
    do {
      while more {
        let page = try await page(of: recoveryZone, since: since, limit: CloudLimits.page)
        copies += page.records.compactMap(CloudRecord.recoveryCopy)
        since = page.token
        more = page.more
      }
      return copies
    } catch CloudFailure.noZone {
      return []
    } catch {
      throw CloudFailure(error).storeError
    }
  }

  public func putRecoveryCopy(_ copy: RecoveryCopy) async throws {
    try await save([CloudRecord.record(of: copy, in: recoveryZone)], in: recoveryZone)
  }

  public func removeRecoveryCopies(names: [Data]) async throws {
    try await delete(names.map { CloudRecord.entryID($0, in: recoveryZone) })
  }
}

extension CloudHistoryStore {
  private func page(
    of zone: CKRecordZone.ID, since: Data?, limit: Int
  ) async throws -> CloudPage {
    try await call { database in
      try await database.changes(
        in: zone, since: since, fields: CloudRecord.entryFields, limit: limit)
    }
  }

  private func replace(_ zone: CKRecordZone.ID) async throws {
    do {
      try await call { try await $0.delete(zone) }
    } catch CloudFailure.noZone, CloudFailure.erased, CloudFailure.reset {
    } catch {
      throw CloudFailure(error).storeError
    }
    try await ask { try await $0.create(zone) }
  }

  /// Returns once every record is stored. The first write makes the zone.
  private func save(_ records: [CKRecord], in zone: CKRecordZone.ID) async throws {
    guard !records.isEmpty else { return }
    try await checkUser()
    do {
      try await modify(CloudLimits.batches(of: records), deleting: false)
    } catch CloudFailure.noZone {
      try await ask { try await $0.create(zone) }
      do {
        try await modify(CloudLimits.batches(of: records), deleting: false)
      } catch {
        throw CloudFailure(error).storeError
      }
    } catch {
      throw CloudFailure(error).storeError
    }
  }

  private func delete(_ ids: [CKRecord.ID]) async throws {
    guard !ids.isEmpty else { return }
    try await checkUser()
    do {
      let records = ids.map { CKRecord(recordType: CloudRecord.entryType, recordID: $0) }
      try await modify(CloudLimits.batches(of: records), deleting: true)
    } catch CloudFailure.noZone {
    } catch {
      throw CloudFailure(error).storeError
    }
  }

  /// Splits a request that iCloud finds too large, as Apple asks.
  private func modify(_ batches: [[CKRecord]], deleting: Bool) async throws {
    var waiting = Array(batches.reversed())
    while let batch = waiting.popLast() {
      do {
        try await modify(batch, deleting: deleting)
      } catch CloudFailure.tooLarge where batch.count > 1 {
        let half = batch.count / 2
        waiting.append(Array(batch[half...]))
        waiting.append(Array(batch[..<half]))
      }
    }
  }

  private func modify(_ batch: [CKRecord], deleting: Bool) async throws {
    let failed = try await call { database in
      try await database.modify(
        saving: deleting ? [] : batch, deleting: deleting ? batch.map(\.recordID) : [])
    }
    let failures = failed.values.map { CloudFailure($0) }
    let worst =
      failures
      .filter { failure in
        if deleting, case .unknownItem = failure { false } else { true }
      }
      .max { $0.weight < $1.weight }
    if let worst {
      notePause(worst)
      throw worst
    }
  }

  /// `call`, with the error the client understands.
  private func ask<Answer: Sendable>(
    _ request: @Sendable (any CloudDatabase) async throws -> Answer
  ) async throws -> Answer {
    do {
      return try await call(request)
    } catch {
      throw CloudFailure(error).storeError
    }
  }

  /// Makes one request, unless iCloud asked for a pause that is not over.
  private func call<Answer: Sendable>(
    _ request: @Sendable (any CloudDatabase) async throws -> Answer
  ) async throws -> Answer {
    if let left = pausedUntil?.timeIntervalSince(now()), left > 0 {
      throw CloudFailure.other(.Busy(retryAfterMs: UInt64(left * 1000)))
    }
    do {
      return try await request(database)
    } catch {
      let failure = CloudFailure(error)
      notePause(failure)
      throw failure
    }
  }

  private func notePause(_ failure: CloudFailure) {
    if case .other(.Busy(let wait)) = failure {
      pausedUntil = now().addingTimeInterval(TimeInterval(wait) / 1000)
    }
  }

  private func signedInUser() async throws -> String {
    let status = try await ask { try await $0.accountStatus() }
    switch status {
    case .available: return try await ask { try await $0.userRecordName() }
    case .noAccount, .restricted: throw HistoryStoreError.SignedOut
    default: throw HistoryStoreError.Unavailable(message: "iCloud is not ready on this device yet")
    }
  }

  /// The user can switch accounts between two requests of one sync.
  private func checkUser() async throws {
    guard let user else {
      throw HistoryStoreError.Unavailable(message: "the iCloud account is not known yet")
    }
    guard try await signedInUser() == user else {
      throw HistoryStoreError.Unavailable(message: "the iCloud account changed; sync again")
    }
  }

  private static func unavailable<Value>(_ work: () throws -> Value) throws -> Value {
    do {
      return try work()
    } catch {
      throw HistoryStoreError.Unavailable(message: error.localizedDescription)
    }
  }
}
