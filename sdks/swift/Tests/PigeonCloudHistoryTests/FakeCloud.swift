// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import CloudKit
import Foundation

@testable import PigeonCloudHistory

/// iCloud in memory: private databases of several users, and what each device
/// would see of them.
final class FakeCloud: @unchecked Sendable {
  struct Zone {
    let life: Int
    var records: [CKRecord.ID: (version: Int, record: CKRecord)] = [:]
  }

  struct State {
    var users: [String: [CKRecordZone.ID: Zone]] = [:]
    /// Zones the user deleted in the system's settings.
    var erased: Set<CKRecordZone.ID> = []
    /// Zones whose data was lost with the user's encryption keys.
    var reset: Set<CKRecordZone.ID> = []
    var tick = 0
    /// The most records one request may hold.
    var limit = 400
    var pageSize = 100
    /// Thrown by the next request, once.
    var nextError: CKError?
    /// Fails these records of a request, and only these.
    var refuses: (@Sendable (CKRecord.ID) -> CKError?)?
    var requests = 0
    var sizes: [Int] = []
    var subscriptions: [CKSubscription] = []
    /// Every byte that ever reached iCloud, names and fields.
    var seen: [Data] = []
  }

  private let lock = NSLock()
  private var state = State()

  func with<Value>(_ body: (inout State) throws -> Value) rethrows -> Value {
    try lock.withLock { try body(&state) }
  }

  func records(of user: String = FakeDatabase.first) -> [CKRecord] {
    with { ($0.users[user] ?? [:]).values.flatMap { $0.records.values.map(\.record) } }
  }

  func entries(of user: String = FakeDatabase.first) -> [CKRecord] {
    records(of: user).filter { $0.recordType == CloudRecord.entryType }
  }

  /// What "Delete Data from iCloud" does.
  func eraseEverything() {
    with { state in
      for (user, zones) in state.users {
        state.erased.formUnion(zones.keys)
        state.users[user] = [:]
      }
    }
  }
}

/// One device's connection to iCloud.
final class FakeDatabase: CloudDatabase, @unchecked Sendable {
  static let first = "_first"
  static let second = "_second"

  struct Device {
    var user = FakeDatabase.first
    var status = CKAccountStatus.available
    /// The user signed in after this many more account questions.
    var switchesAfter: Int?
  }

  let cloud: FakeCloud
  private let lock = NSLock()
  private var device = Device()

  init(_ cloud: FakeCloud) { self.cloud = cloud }

  func set<Value>(_ setting: WritableKeyPath<Device, Value>, _ value: Value) {
    lock.withLock { device[keyPath: setting] = value }
  }

  private var user: String { lock.withLock { device.user } }

  func accountStatus() async throws -> CKAccountStatus {
    lock.withLock {
      if let left = device.switchesAfter {
        if left == 0 { device.user = Self.second }
        device.switchesAfter = left == 0 ? nil : left - 1
      }
      return device.status
    }
  }

  func userRecordName() async throws -> String { user }

  func changes(
    in zone: CKRecordZone.ID, since: Data?, fields: [String], limit: Int
  ) async throws -> CloudPage {
    let user = user
    return try cloud.with { state in
      let held = try Self.request(zone, user, &state)
      var version = 0
      if let since {
        let parts = String(bytes: since, encoding: .utf8)?.split(separator: ".").compactMap {
          Int($0)
        }
        guard let parts, parts.count == 2, parts[0] == held.life else {
          throw CKError(.changeTokenExpired)
        }
        version = parts[1]
      }
      let waiting = held.records.values.filter { $0.version > version }
        .sorted { $0.version < $1.version }
      let page = waiting.prefix(min(limit, state.pageSize))
      return CloudPage(
        records: page.map { Self.copy($0.record, fields: fields) },
        token: Data("\(held.life).\(page.last?.version ?? version)".utf8),
        more: page.count < waiting.count)
    }
  }

  func modify(
    saving records: [CKRecord], deleting ids: [CKRecord.ID]
  ) async throws -> [CKRecord.ID: any Error] {
    let user = user
    let saved = try records.map { try Self.stored($0) }
    return try cloud.with { state in
      guard let zoneID = (records.first?.recordID ?? ids.first)?.zoneID else { return [:] }
      var zone = try Self.request(zoneID, user, &state)
      state.sizes.append(records.count + ids.count)
      guard records.count + ids.count <= state.limit else { throw CKError(.limitExceeded) }
      var failures: [CKRecord.ID: any Error] = [:]
      for (record, seen) in saved {
        if let error = state.refuses?(record.recordID) {
          failures[record.recordID] = error
          continue
        }
        state.tick += 1
        state.seen += seen
        zone.records[record.recordID] = (state.tick, record)
      }
      for id in ids {
        if zone.records.removeValue(forKey: id) == nil { failures[id] = CKError(.unknownItem) }
      }
      state.users[user]?[zoneID] = zone
      return failures
    }
  }

  func record(_ id: CKRecord.ID) async throws -> CKRecord {
    let user = user
    return try cloud.with { state in
      let zone = try Self.request(id.zoneID, user, &state)
      guard let held = zone.records[id] else { throw CKError(.unknownItem) }
      return held.record
    }
  }

  func create(_ zone: CKRecordZone.ID) async throws {
    let user = user
    cloud.with { state in
      state.erased.remove(zone)
      state.tick += 1
      if state.users[user]?[zone] == nil {
        state.users[user, default: [:]][zone] = FakeCloud.Zone(life: state.tick)
      }
    }
  }

  func delete(_ zone: CKRecordZone.ID) async throws {
    let user = user
    cloud.with { state in
      state.reset.remove(zone)
      state.users[user]?[zone] = nil
    }
  }

  func subscribe(_ subscription: CKSubscription) async throws {
    cloud.with { $0.subscriptions.append(subscription) }
  }

  private static func request(
    _ zone: CKRecordZone.ID, _ user: String, _ state: inout FakeCloud.State
  ) throws -> FakeCloud.Zone {
    state.requests += 1
    if let error = state.nextError {
      state.nextError = nil
      throw error
    }
    if state.erased.contains(zone) { throw CKError(.userDeletedZone) }
    if state.reset.contains(zone) {
      throw CKError(.zoneNotFound, userInfo: [CKErrorUserDidResetEncryptedDataKey: true])
    }
    guard let held = state.users[user]?[zone] else { throw CKError(.zoneNotFound) }
    return held
  }

  private static func copy(_ record: CKRecord, fields: [String]) -> CKRecord {
    let copy = CKRecord(recordType: record.recordType, recordID: record.recordID)
    for field in fields { copy[field] = record[field] }
    return copy
  }

  /// iCloud keeps its own copy of a file, and all that it could read.
  private static func stored(_ record: CKRecord) throws -> (CKRecord, [Data]) {
    let copy = CKRecord(recordType: record.recordType, recordID: record.recordID)
    var seen = [Data(record.recordID.recordName.utf8), Data(record.recordID.zoneID.zoneName.utf8)]
    for field in record.allKeys() {
      seen.append(Data(field.utf8))
      switch record[field] {
      case let data as Data:
        copy[field] = data
        seen.append(data)
      case let asset as CKAsset:
        let bytes = try Data(contentsOf: asset.fileURL ?? URL.temporaryDirectory)
        let file = URL.temporaryDirectory.appending(path: "fake-cloud-\(UUID().uuidString)")
        try bytes.write(to: file)
        copy[field] = CKAsset(fileURL: file)
        seen.append(bytes)
      default:
        throw CKError(.invalidArguments)
      }
    }
    return (copy, seen)
  }
}

extension CKError {
  init(_ code: Code, userInfo: [String: Any]) {
    self.init(_nsError: NSError(domain: CKErrorDomain, code: code.rawValue, userInfo: userInfo))
  }
}
