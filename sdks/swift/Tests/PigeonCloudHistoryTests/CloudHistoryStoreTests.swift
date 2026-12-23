// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import CloudKit
import PigeonClientSDK
import XCTest

@testable import PigeonCloudHistory

/// What the store does with each answer of CloudKit.
final class CloudHistoryStoreTests: XCTestCase {
  private let cloud = FakeCloud()
  private let clock = TestClock()
  private lazy var database = FakeDatabase(cloud)
  private lazy var store = device(database)

  private func device(_ database: FakeDatabase) -> CloudHistoryStore {
    let clock = clock
    return CloudHistoryStore(
      container: "iCloud.example", account: "sam", database: database, now: { clock.now })
  }

  private func entry(_ name: UInt8, _ byte: UInt8 = 0, size: Int = 300) -> HistoryEntry {
    HistoryEntry(
      name: Data(repeating: name, count: 16), keyId: Data(repeating: 1, count: 16),
      bytes: Data(repeating: byte, count: size))
  }

  /// `nil` when it succeeds.
  private func error(_ call: () async throws -> Void) async -> HistoryStoreError? {
    do {
      try await call()
      return nil
    } catch {
      return error as? HistoryStoreError
    }
  }

  private func open() async throws { _ = try await store.owner() }

  func testAZoneThatNeverExistedReadsAsEmptyAndIsMadeByTheFirstWrite() async throws {
    try await open()
    let empty = try await store.changes(since: nil)
    XCTAssertEqual(empty, HistoryChanges(entries: [], cursor: Data(), more: false))
    try await store.put(entries: [entry(1)])
    let changes = try await store.changes(since: empty.cursor)
    XCTAssertEqual(changes.entries, [entry(1)])
  }

  func testChangesComeInPagesFromTheCursor() async throws {
    try await open()
    cloud.with { $0.pageSize = 2 }
    try await store.put(entries: (1...5).map { entry($0) })
    var names: [Data] = []
    var cursor: Data?
    var more = true
    while more {
      let page = try await store.changes(since: cursor)
      XCTAssertLessThanOrEqual(page.entries.count, 2)
      names += page.entries.map(\.name)
      (cursor, more) = (page.cursor, page.more)
    }
    XCTAssertEqual(names, (1...5).map { entry($0).name })
    let nothing = try await store.changes(since: cursor)
    XCTAssertEqual(nothing.entries, [])
  }

  func testAnExpiredCursorStartsOver() async throws {
    try await open()
    try await store.put(entries: [entry(1), entry(2)])
    let read = try await store.changes(since: nil)
    try await store.clear()
    try await store.put(entries: [entry(3)])
    let again = try await store.changes(since: read.cursor)
    XCTAssertEqual(again.entries, [entry(3)])
  }

  func testTheLastOfTwoWritesToOneNameStays() async throws {
    let other = device(FakeDatabase(cloud))
    for store in [store, other] { _ = try await store.owner() }
    try await store.put(entries: [entry(1, 7)])
    try await other.put(entries: [entry(1, 8)])
    for store in [store, other] {
      let changes = try await store.changes(since: nil)
      XCTAssertEqual(changes.entries, [entry(1, 8)])
    }
  }

  func testATooLargeRequestIsSplitUntilICloudTakesIt() async throws {
    try await open()
    cloud.with { $0.limit = 3 }
    try await store.put(entries: (1...10).map { entry($0) })
    XCTAssertEqual(cloud.entries().count, 10)
    try await store.remove(names: (1...10).map { entry($0).name })
    XCTAssertEqual(cloud.entries().count, 0)
  }

  func testARequestStaysUnderTheSizeAppleNames() async throws {
    try await open()
    try await store.put(entries: (1...20).map { entry($0, size: 256 * 1024) })
    let largest = cloud.with { $0.sizes.max() }
    XCTAssertEqual(largest, 5)
    XCTAssertEqual(cloud.entries().count, 20)
  }

  func testOneRefusedRecordFailsThePutAndTheRestIsStored() async throws {
    try await open()
    let refused = CloudRecord.entryID(entry(2).name, in: await store.zone)
    cloud.with {
      $0.refuses = { $0.recordName == refused.recordName ? CKError(.quotaExceeded) : nil }
    }
    let full = await error { try await store.put(entries: (1...3).map { entry($0) }) }
    XCTAssertEqual(full, .Full)
    XCTAssertEqual(cloud.entries().count, 2)
  }

  func testAPauseICloudAsksForIsKept() async throws {
    try await open()
    try await store.put(entries: [entry(1)])
    cloud.with {
      $0.nextError = CKError(.requestRateLimited, userInfo: [CKErrorRetryAfterKey: 20.0])
    }
    var busy = await error { _ = try await store.changes(since: nil) }
    XCTAssertEqual(busy, .Busy(retryAfterMs: 20_000))
    let requests = cloud.with { $0.requests }
    clock.pass(5)
    busy = await error { _ = try await store.changes(since: nil) }
    XCTAssertEqual(busy, .Busy(retryAfterMs: 15_000))
    XCTAssertEqual(cloud.with { $0.requests }, requests, "iCloud was not asked")
    clock.pass(15)
    let changes = try await store.changes(since: nil)
    XCTAssertEqual(changes.entries, [entry(1)])
  }

  func testEachICloudErrorSaysWhatHappened() async throws {
    try await open()
    try await store.put(entries: [entry(1)])
    let expected: [(CKError.Code, HistoryStoreError)] = [
      (.quotaExceeded, .Full), (.notAuthenticated, .SignedOut), (.userDeletedZone, .Erased),
    ]
    for (code, expected) in expected {
      cloud.with { $0.nextError = CKError(code) }
      let thrown = await error { try await store.put(entries: [entry(2)]) }
      XCTAssertEqual(thrown, expected)
    }
    for code in [CKError.Code.networkUnavailable, .networkFailure, .internalError] {
      cloud.with { $0.nextError = CKError(code) }
      let thrown = await error { try await store.put(entries: [entry(2)]) }
      guard case .Unavailable = thrown else {
        return XCTFail("\(code): \(String(describing: thrown))")
      }
    }
  }

  func testNobodySignedInIsNotAnError() async throws {
    for status in [CKAccountStatus.noAccount, .restricted] {
      database.set(\.status, status)
      let thrown = await error { try await open() }
      XCTAssertEqual(thrown, .SignedOut)
    }
    database.set(\.status, .temporarilyUnavailable)
    guard case .Unavailable = await error({ try await open() }) else {
      return XCTFail("signed out")
    }
  }

  func testRestoringMakesANewZoneOnlyWhereTheUserLostOne() async throws {
    try await open()
    try await store.put(entries: [entry(1)])
    try await store.restore()
    XCTAssertEqual(cloud.entries().count, 1, "a good zone stays")

    cloud.eraseEverything()
    let erased = await error { try await store.put(entries: [entry(2)]) }
    XCTAssertEqual(erased, .Erased)
    try await store.restore()
    try await store.put(entries: [entry(2)])
    XCTAssertEqual(cloud.entries().count, 1)

    let zone = await store.zone
    cloud.with { _ = $0.reset.insert(zone) }
    let reset = await error { _ = try await store.changes(since: nil) }
    XCTAssertEqual(reset, .Erased)
    try await store.restore()
    let empty = try await store.changes(since: nil)
    XCTAssertEqual(empty.entries, [])
  }

  func testAttachmentsAreFilesApartFromTheEntries() async throws {
    try await open()
    let id = Data(repeating: 9, count: 32)
    let sealed = Data(repeating: 5, count: 1_048_616)
    try await store.putMedia(id: id, sealed: sealed)
    let read = try await store.media(id: id)
    XCTAssertEqual(read, sealed)
    let changes = try await store.changes(since: nil)
    XCTAssertEqual(changes.entries, [])
    try await store.removeMedia(ids: [id, id])
    let gone = try await store.media(id: id)
    XCTAssertNil(gone)
  }

  func testAPushIsRecognizedByItsSubscription() async throws {
    try await store.watchForChanges()
    let subscription = try XCTUnwrap(cloud.with { $0.subscriptions.first })
    XCTAssertEqual(subscription.notificationInfo?.shouldSendContentAvailable, true)
    XCTAssertNil(subscription.notificationInfo?.alertBody)
    func push(_ id: String) -> [AnyHashable: Any] {
      ["aps": ["content-available": 1], "ck": ["ce": 2, "met": ["sid": id, "dbs": 1]]]
    }
    XCTAssertTrue(store.isHistoryChange(push(subscription.subscriptionID)))
    XCTAssertFalse(store.isHistoryChange(push("another")))
    XCTAssertFalse(store.isHistoryChange(["aps": ["alert": "hello"]]))
  }
}
