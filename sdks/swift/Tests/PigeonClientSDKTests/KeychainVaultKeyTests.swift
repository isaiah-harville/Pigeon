// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import Security
import XCTest

@testable import PigeonClientSDK

final class KeychainVaultKeyTests: XCTestCase {
  private let keychain = FakeKeychain()
  private let gated = "key.gated"

  private var vaultKey: KeychainVaultKey {
    let keychain = keychain
    return KeychainVaultKey(service: "test", account: "key", keychain: keychain) {
      keychain.hasPasscode
    }
  }

  private func load() throws -> Data { try vaultKey.load(reason: "Open your messages") }

  func testTheKeyAsksForTheOwnerAndIsUnreadableWhileLocked() throws {
    let key = try vaultKey.create()

    XCTAssertEqual(key.count, 32)
    XCTAssertEqual(try load(), key)
    let item = try XCTUnwrap(keychain.item("key"))
    XCTAssertNil(item.accessible, "stored behind an access control")
    XCTAssertFalse(item.synchronizable)
    keychain.set(\.isLocked, true)
    XCTAssertThrowsError(try load()) { XCTAssertEqual($0 as? KeychainKeyError, .locked) }
    keychain.set(\.isLocked, false)
    keychain.set(\.ownerAgrees, false)
    XCTAssertThrowsError(try load()) { XCTAssertEqual($0 as? KeychainKeyError, .ownerRefused) }
  }

  func testAKeyIsNeverReplacedAndAMissingOneIsNamed() throws {
    XCTAssertThrowsError(try load()) { XCTAssertEqual($0 as? KeychainKeyError, .missing) }
    let key = try vaultKey.create()
    XCTAssertThrowsError(try vaultKey.create()) {
      XCTAssertEqual($0 as? KeychainKeyError, .alreadyExists)
    }
    XCTAssertEqual(try load(), key)
    try vaultKey.delete()
    try vaultKey.delete()
    XCTAssertEqual(keychain.accounts, [])
  }

  func testAPasscodeSetLaterMovesTheSameKeyBehindTheOwner() throws {
    keychain.set(\.hasPasscode, false)
    let key = try vaultKey.create()
    XCTAssertEqual(try load(), key)
    XCTAssertEqual(
      keychain.item("key")?.accessible, kSecAttrAccessibleWhenUnlockedThisDeviceOnly as String)

    keychain.set(\.hasPasscode, true)

    XCTAssertEqual(try load(), key)
    XCTAssertEqual(keychain.accounts, ["key"])
    XCTAssertNil(try XCTUnwrap(keychain.item("key")).accessible)
    XCTAssertEqual(try load(), key)
  }

  func testAnInterruptedMoveNeverLosesTheKey() throws {
    let failures: [(FakeKeychain) -> Void] = [
      { $0.set(\.refusesToAdd, ["key.gated"]) },
      { $0.set(\.refusesToDelete, ["key"]) },
      { $0.set(\.refusesToAdd, ["key"]) },
    ]
    for (index, fail) in failures.enumerated() {
      try vaultKey.delete()
      keychain.set(\.hasPasscode, false)
      let key = try vaultKey.create()
      keychain.set(\.hasPasscode, true)
      fail(keychain)

      XCTAssertEqual(try load(), key, "failure \(index)")
      XCTAssertEqual(try load(), key, "failure \(index)")
      XCTAssertEqual(keychain.accounts, ["key"], "failure \(index)")
      XCTAssertNil(try XCTUnwrap(keychain.item("key")).accessible, "failure \(index)")
    }
  }

  func testAnOwnerWhoRefusesTheMoveGetsNoKeyAndLosesNothing() throws {
    keychain.set(\.hasPasscode, false)
    let key = try vaultKey.create()
    keychain.set(\.hasPasscode, true)
    keychain.set(\.ownerAgrees, false)
    XCTAssertThrowsError(try load()) { XCTAssertEqual($0 as? KeychainKeyError, .ownerRefused) }
    keychain.set(\.ownerAgrees, true)
    XCTAssertEqual(try load(), key)
  }

  func testAKeyThatCannotBeGuardedIsNotStoredUnguarded() throws {
    keychain.set(\.refusesToAdd, ["key"])
    XCTAssertThrowsError(try vaultKey.create())
    XCTAssertEqual(keychain.accounts, [])
  }
}
