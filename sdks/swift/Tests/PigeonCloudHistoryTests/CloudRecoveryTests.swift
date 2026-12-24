// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import CloudKit
import PigeonClientSDK
import XCTest

@testable import PigeonCloudHistory

/// A recovery key beside history in iCloud.
final class CloudRecoveryTests: XCTestCase {
  private let person = Person()

  private func backedUp() async throws -> (phone: TestDevice, bob: String, key: String) {
    let phone = try person.device("phone")
    let bob = try phone.meet("Bob", of: person)
    try phone.send("old", to: bob)
    let key = try phone.client.createRecoveryKey()
    try phone.client.confirmRecoveryKey(typed: key)
    let state = try await phone.sync()
    XCTAssertEqual(state, .current)
    return (phone, bob, key)
  }

  func testTheKeyOpensHistoryWhenICloudKeychainIsLost() async throws {
    let (_, bob, key) = try await backedUp()
    let next = try person.device("next", syncsKeys: false)
    next.keychain.arrive()
    var state = try await next.sync()
    XCTAssertEqual(state, .waitingForKeys)
    let found = try await next.client.findHistoryBackup(key: key)
    XCTAssertNotNil(found.backedUpAtMs)
    _ = try await next.client.restoreHistory(key: key)
    state = try await next.sync()
    XCTAssertEqual(state, .current)
    XCTAssertEqual(try next.texts(with: bob), ["old"])
  }

  func testICloudNeverSeesTheKey() async throws {
    let (_, _, key) = try await backedUp()
    let compact = key.replacingOccurrences(of: " ", with: "")
    for bytes in person.cloud.with({ $0.seen }) {
      XCTAssertNil(bytes.range(of: Data(key.utf8)))
      XCTAssertNil(bytes.range(of: Data(compact.utf8)))
    }
  }

  func testDeletingAllHistoryLeavesTheKeyWorking() async throws {
    let (phone, bob, key) = try await backedUp()
    try phone.client.deleteAllHistory()
    _ = try await phone.sync()
    try phone.send("later", to: bob)
    _ = try await phone.sync()
    let next = try person.device("next", syncsKeys: false)
    _ = try await next.client.restoreHistory(key: key)
    _ = try await next.sync()
    XCTAssertEqual(try next.texts(with: bob), ["later"])
  }

  func testUploadingAgainAfterErasingICloudRestoresTheBackupToo() async throws {
    let (phone, bob, key) = try await backedUp()
    person.cloud.eraseEverything()
    let erased = try await phone.sync()
    XCTAssertEqual(erased, .erased)
    try await phone.client.restartHistoryStore()
    let state = try await phone.sync()
    XCTAssertEqual(state, .current)
    let next = try person.device("next", syncsKeys: false)
    _ = try await next.client.restoreHistory(key: key)
    _ = try await next.sync()
    XCTAssertEqual(try next.texts(with: bob), ["old"])
  }
}
