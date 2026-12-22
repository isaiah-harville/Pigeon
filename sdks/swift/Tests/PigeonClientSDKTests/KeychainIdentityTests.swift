// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import Security
import XCTest

@testable import PigeonClientSDK

final class KeychainIdentityTests: XCTestCase {
  private let keychain = FakeKeychain()
  private let group = IdentityPurposeRequest(
    kind: .groupCapability, groupId: Data(repeating: 7, count: 32))
  private let mls = IdentityPurposeRequest(kind: .mls, groupId: Data())
  private let root = IdentityPurposeRequest(kind: .root, groupId: Data())

  private var location: KeychainIdentity.Location {
    KeychainIdentity.Location(service: "test", rootAccessGroup: "shared", keychain: keychain)
  }

  func testOnlyTheRootKeyIsReadableWhileLockedAndNoneSyncs() throws {
    let identity = try KeychainIdentity.create(at: location)
    let publicKey = try identity.ensurePublicKey(purpose: root)
    for purpose in [mls, group] { _ = try identity.ensurePublicKey(purpose: purpose) }

    let whileUnlocked = kSecAttrAccessibleWhenUnlockedThisDeviceOnly as String
    for account in keychain.accounts {
      let item = try XCTUnwrap(keychain.item(account))
      let isRoot = account == "identity.root.mldsa65.seed"
      XCTAssertEqual(
        item.accessible,
        isRoot
          ? kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly as String : whileUnlocked, account)
      XCTAssertEqual(item.accessGroup, isRoot ? "shared" : nil, account)
      XCTAssertFalse(item.synchronizable, account)
    }
    XCTAssertEqual(keychain.accounts.count, 3)
    keychain.set(\.isLocked, true)
    let relaunched = try KeychainIdentity(at: location)
    XCTAssertEqual(try relaunched.ensurePublicKey(purpose: root), publicKey)
    XCTAssertEqual(try relaunched.sign(purpose: root, message: Data("m".utf8)).count, 3_309)
    for purpose in [mls, group] {
      XCTAssertThrowsError(try relaunched.sign(purpose: purpose, message: Data())) { error in
        guard case PlatformError.Unavailable = error else { return XCTFail("\(error)") }
      }
      XCTAssertThrowsError(try relaunched.ensurePublicKey(purpose: purpose))
    }
    XCTAssertEqual(keychain.accounts.count, 3, "a locked key is not a missing one")
  }

  func testPreloadedKeysSignAfterTheScreenLocksAndPreloadMakesNone() throws {
    let first = try KeychainIdentity.create(at: location)
    let made = try first.ensurePublicKey(purpose: group)
    let relaunched = try KeychainIdentity(at: location)

    relaunched.preload(groupIds: [
      String(repeating: "07", count: 32), String(repeating: "08", count: 32),
    ])

    XCTAssertEqual(keychain.accounts.count, 2, "the root key and one group key")
    keychain.set(\.isLocked, true)
    XCTAssertEqual(try relaunched.ensurePublicKey(purpose: group), made)
    XCTAssertNoThrow(try relaunched.sign(purpose: group, message: Data()))
    XCTAssertThrowsError(try relaunched.sign(purpose: mls, message: Data()))
  }

  func testAnIdentityIsNeverReplacedOrMadeByAccident() throws {
    XCTAssertThrowsError(try KeychainIdentity(at: location)) {
      XCTAssertEqual($0 as? KeychainKeyError, .missing)
    }
    let identity = try KeychainIdentity.create(at: location)
    XCTAssertThrowsError(try KeychainIdentity.create(at: location)) {
      XCTAssertEqual($0 as? KeychainKeyError, .alreadyExists)
    }
    XCTAssertThrowsError(try identity.sign(purpose: mls, message: Data()))
    XCTAssertEqual(keychain.accounts.count, 1, "signing makes no key")
  }

  func testErasingDeletesEveryKeyAndCanBeRunAgain() throws {
    let identity = try KeychainIdentity.create(at: location)
    for purpose in [mls, group] { _ = try identity.ensurePublicKey(purpose: purpose) }
    keychain.set(\.refusesToDelete, ["identity.mls.mldsa65.seed"])

    XCTAssertThrowsError(try KeychainIdentity.erase(at: location))
    XCTAssertTrue(keychain.accounts.contains("identity.root.mldsa65.seed"))
    try KeychainIdentity.erase(at: location)

    XCTAssertEqual(keychain.accounts, [])
    let next = try KeychainIdentity.create(at: location)
    XCTAssertNotEqual(
      try next.ensurePublicKey(purpose: root), try identity.ensurePublicKey(purpose: root))
  }

  func testTheSystemKeychainKeepsAndErasesTheKeys() throws {
    let real = KeychainIdentity.Location(
      service: "app.pigeonwire.sdk-tests.\(UUID().uuidString)", rootAccessGroup: nil)
    defer { try? KeychainIdentity.erase(at: real) }
    let made = try KeychainIdentity.create(at: real)
    let keys = try [root, mls, group].map { try made.ensurePublicKey(purpose: $0) }

    let relaunched = try KeychainIdentity(at: real)
    XCTAssertEqual(
      try [root, mls, group].map { try relaunched.ensurePublicKey(purpose: $0) }, keys)
    try KeychainIdentity.erase(at: real)

    XCTAssertThrowsError(try KeychainIdentity(at: real)) {
      XCTAssertEqual($0 as? KeychainKeyError, .missing)
    }
  }
}
