// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import CloudKit
import Foundation

/// The iCloud calls the history store makes, so tests can stand in for it.
protocol CloudDatabase: Sendable {
  func accountStatus() async throws -> CKAccountStatus
  func userRecordName() async throws -> String
  /// `since` is a server change token, archived.
  func changes(
    in zone: CKRecordZone.ID, since: Data?, fields: [String], limit: Int
  ) async throws -> CloudPage
  /// Overwrites what is there, so the last of two devices wins. That is safe:
  /// of two copies of one entry every device picks the same, and one that sees
  /// the other copy in the store writes its own again. Each record succeeds or
  /// fails by itself.
  func modify(
    saving records: [CKRecord], deleting ids: [CKRecord.ID]
  ) async throws -> [CKRecord.ID: any Error]
  func record(_ id: CKRecord.ID) async throws -> CKRecord
  func create(_ zone: CKRecordZone.ID) async throws
  func delete(_ zone: CKRecordZone.ID) async throws
  func subscribe(_ subscription: CKSubscription) async throws
}

struct CloudPage: Sendable {
  var records: [CKRecord]
  var token: Data
  var more: Bool
}

/// The private database of the signed-in iCloud user.
struct PrivateCloudDatabase: CloudDatabase {
  private static func waits() -> CKOperation.Configuration {
    let configuration = CKOperation.Configuration()
    configuration.timeoutIntervalForRequest = 30
    configuration.timeoutIntervalForResource = 90
    configuration.qualityOfService = .userInitiated
    return configuration
  }

  let container: CKContainer

  init(container identifier: String) {
    container = CKContainer(identifier: identifier)
  }

  private func ask<Answer: Sendable>(
    _ body: @Sendable (CKDatabase) async throws -> Answer
  ) async throws -> Answer {
    try await container.privateCloudDatabase
      .configuredWith(configuration: Self.waits(), body: body)
  }

  /// Something iCloud says nothing about counts as failed.
  private static func answer<Value>(_ result: Result<Value, any Error>?) throws -> Value {
    guard let result else { throw CKError(.internalError) }
    return try result.get()
  }

  func accountStatus() async throws -> CKAccountStatus {
    try await container.accountStatus()
  }

  func userRecordName() async throws -> String {
    try await container.userRecordID().recordName
  }

  func changes(
    in zone: CKRecordZone.ID, since: Data?, fields: [String], limit: Int
  ) async throws -> CloudPage {
    let since = since.flatMap { archive in
      try? NSKeyedUnarchiver.unarchivedObject(ofClass: CKServerChangeToken.self, from: archive)
    }
    return try await ask { database in
      let page = try await database.recordZoneChanges(
        inZoneWith: zone, since: since, desiredKeys: fields, resultsLimit: limit)
      return CloudPage(
        records: try page.modificationResultsByID.values.map { try $0.get().record },
        token: try NSKeyedArchiver.archivedData(
          withRootObject: page.changeToken, requiringSecureCoding: true),
        more: page.moreComing)
    }
  }

  func modify(
    saving records: [CKRecord], deleting ids: [CKRecord.ID]
  ) async throws -> [CKRecord.ID: any Error] {
    try await ask { database in
      let results = try await database.modifyRecords(
        saving: records, deleting: ids, savePolicy: .allKeys, atomically: false)
      var failures: [CKRecord.ID: any Error] = [:]
      for id in records.map(\.recordID) {
        do { _ = try Self.answer(results.saveResults[id]) } catch { failures[id] = error }
      }
      for id in ids {
        do { try Self.answer(results.deleteResults[id]) } catch { failures[id] = error }
      }
      return failures
    }
  }

  func record(_ id: CKRecord.ID) async throws -> CKRecord {
    try await ask { try await $0.record(for: id) }
  }

  func create(_ zone: CKRecordZone.ID) async throws {
    try await ask { database in
      let results = try await database.modifyRecordZones(
        saving: [CKRecordZone(zoneID: zone)], deleting: [])
      _ = try Self.answer(results.saveResults[zone])
    }
  }

  func delete(_ zone: CKRecordZone.ID) async throws {
    try await ask { database in
      let results = try await database.modifyRecordZones(saving: [], deleting: [zone])
      try Self.answer(results.deleteResults[zone])
    }
  }

  func subscribe(_ subscription: CKSubscription) async throws {
    try await ask { database in
      let results = try await database.modifySubscriptions(saving: [subscription], deleting: [])
      _ = try Self.answer(results.saveResults[subscription.subscriptionID])
    }
  }
}
