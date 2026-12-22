// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import XCTest

@testable import PigeonClientSDK

/// What an app that holds its own keys does across a lock, a cold launch, an
/// import, and a reset.
final class HostKeyedVaultTests: XCTestCase {
  private let keychain = FakeKeychain()
  private var home: URL!

  override func setUpWithError() throws { home = try temporaryHome() }
  override func tearDownWithError() throws { try? FileManager.default.removeItem(at: home) }

  private var location: KeychainIdentity.Location {
    KeychainIdentity.Location(service: "test", rootAccessGroup: nil, keychain: keychain)
  }

  private var vaultKey: KeychainVaultKey {
    let keychain = keychain
    return KeychainVaultKey(service: "test", account: "vault", keychain: keychain) {
      keychain.hasPasscode
    }
  }

  private var storage: URL { home.appendingPathComponent("vault") }

  private func vault(_ key: Data, _ identity: KeychainIdentity) -> HostKeyedVault {
    HostKeyedVault(storage: storage, vaultKey: key, identity: identity)
  }

  private func bob() throws -> MessagingClient {
    try MessagingClient.create(
      config: MessagingConfig(
        storageDir: home.appendingPathComponent("bob").path, passphrase: "bob", relayCaFile: nil),
      name: "Bob", relays: [])
  }

  func testAClientThatWasOpenKeepsWorkingAfterTheScreenLocks() throws {
    let identity = try KeychainIdentity.create(at: location)
    let ada = try vault(vaultKey.create(), identity).create(name: "Ada", relays: [])
    ada.close()
    let reopened = try vault(
      vaultKey.load(reason: "Open"), KeychainIdentity(at: location)
    ).open()
    keychain.set(\.isLocked, true)

    let added = try reopened.addContact(card: bob().cardLink(), mutual: true)

    XCTAssertEqual(added.name, "Bob")
    XCTAssertEqual(reopened.memberId(), ada.memberId())
  }

  func testAColdLaunchWhileLockedDrainsWithoutTheVaultAndOpensAfterUnlock() async throws {
    let identity = try KeychainIdentity.create(at: location)
    let relay = "ws://127.0.0.1:1/ws"
    let ada = try vault(vaultKey.create(), identity).create(name: "Ada", relays: [relay])
    let delivery = BackgroundDelivery(
      directory: home.appendingPathComponent("wake"), identity: location)
    try delivery.enable(for: ada)
    let items = keychain.accounts
    ada.close()
    keychain.set(\.isLocked, true)

    XCTAssertThrowsError(try vaultKey.load(reason: "Open")) {
      XCTAssertEqual($0 as? KeychainKeyError, .locked)
    }
    let drained = await delivery.drain(budget: .seconds(2))

    XCTAssertEqual(drained?.unreachable, [relay], "the root key signed in without the vault")
    XCTAssertEqual(keychain.accounts, items, "no copy of the root key is made")
    keychain.set(\.isLocked, false)
    let opened = try vault(vaultKey.load(reason: "Open"), KeychainIdentity(at: location)).open()
    XCTAssertEqual(try delivery.receiveSpooled(into: opened), SpoolDrain(applied: 0, kept: 0))
    try delivery.disable(applyingTo: opened)
    XCTAssertNoThrow(try KeychainIdentity(at: location), "the root key is not the delivery's")
  }

  // --8<-- [start:open]
  func openMessages(
    storage: URL, vaultKey: KeychainVaultKey, identity location: KeychainIdentity.Location,
    name: String, relays: [String]
  ) throws -> MessagingClient {
    if messagingIdentityExists(storageDir: storage.path) {
      let key = try vaultKey.load(reason: "Open your messages")
      return try HostKeyedVault(
        storage: storage, vaultKey: key, identity: KeychainIdentity(at: location)
      ).open()
    }
    // A first run that crashed can leave keys that no vault uses.
    try eraseMessages(storage: storage, vaultKey: vaultKey, identity: location)
    return try HostKeyedVault(
      storage: storage, vaultKey: vaultKey.create(),
      identity: KeychainIdentity.create(at: location)
    ).create(name: name, relays: relays)
  }
  // --8<-- [end:open]

  // --8<-- [start:erase]
  func eraseMessages(
    storage: URL, vaultKey: KeychainVaultKey, identity location: KeychainIdentity.Location
  ) throws {
    try eraseMessagingStorage(storageDir: storage.path)
    try KeychainIdentity.erase(at: location)
    try vaultKey.delete()
  }
  // --8<-- [end:erase]

  func testTheGuidesOpenAndEraseWork() throws {
    _ = try vaultKey.create()
    func open() throws -> MessagingClient {
      try openMessages(
        storage: storage, vaultKey: vaultKey, identity: location, name: "Ada", relays: [])
    }
    let first = try open()
    first.close()
    let again = try open()
    XCTAssertEqual(again.memberId(), first.memberId())
    again.close()
    try eraseMessages(storage: storage, vaultKey: vaultKey, identity: location)
    XCTAssertNotEqual(try open().memberId(), first.memberId())
  }

  func testAPasscodeSetLaterStillOpensTheVault() throws {
    keychain.set(\.hasPasscode, false)
    let identity = try KeychainIdentity.create(at: location)
    try vault(vaultKey.create(), identity).create(name: "Ada", relays: []).close()

    keychain.set(\.hasPasscode, true)

    for _ in 0..<2 {
      try vault(vaultKey.load(reason: "Open"), identity).open().close()
    }
  }

  func testAResetErasesTheVaultAndEveryKeyAndCanBeRunAgain() throws {
    let identity = try KeychainIdentity.create(at: location)
    let oldKey = try vaultKey.create()
    let ada = try vault(oldKey, identity).create(name: "Ada", relays: [])
    ada.close()
    for _ in 0..<2 {
      try eraseMessages(storage: storage, vaultKey: vaultKey, identity: location)
    }
    XCTAssertEqual(keychain.accounts, [])

    let fresh = try vault(vaultKey.create(), .create(at: location))
    XCTAssertFalse(fresh.exists)
    let next = try fresh.create(name: "Ada", relays: [])

    XCTAssertNotEqual(next.memberId(), ada.memberId())
    next.close()
    XCTAssertThrowsError(try vault(oldKey, KeychainIdentity(at: location)).open())
  }

  func testAnAppMovesInOnceAndItsOldCoreCanNeverRunAgain() throws {
    let identity = try KeychainIdentity.create(at: location)
    let app = try AppFixture.load()
    let store = InMemoryCheckpoints(app.alice.checkpointRecord)
    let host = HostKeyedVault(
      storage: storage, vaultKey: Data(repeating: 9, count: 32), identity: app.alice.identity)

    XCTAssertThrowsError(
      try HostKeyedVault(
        storage: storage, vaultKey: Data(repeating: 9, count: 32), identity: identity
      ).importApp(from: store, state: app.alice.state(relays: [])), "someone else's keys")
    XCTAssertFalse(host.exists)
    let alice = try host.importApp(from: store, state: app.alice.state(relays: []))

    XCTAssertEqual(try alice.contacts().map(\.name), ["Bob"])
    XCTAssertEqual(try alice.groups().map(\.name), ["Birds"])
    XCTAssertTrue(host.exists)
    XCTAssertThrowsError(try FfiClient(identity: app.alice.identity, store: store))
  }
}
