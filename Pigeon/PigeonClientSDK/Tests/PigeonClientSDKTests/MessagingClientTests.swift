// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import PigeonClientSDK
import XCTest

/// The SDK from Swift without a relay: identities, contacts, trust levels,
/// and the errors a host handles.
final class MessagingClientTests: XCTestCase {
  private let relay = "wss://relay.invalid/ws"
  private var home: URL!

  override func setUpWithError() throws {
    home = try temporaryHome()
  }

  override func tearDownWithError() throws {
    try? FileManager.default.removeItem(at: home)
  }

  private func config(_ name: String, passphrase: String = "a passphrase") -> MessagingConfig {
    MessagingConfig(
      storageDir: home.appendingPathComponent(name).path, passphrase: passphrase,
      relayCaFile: nil)
  }

  private func create(_ name: String) throws -> MessagingClient {
    try MessagingClient.create(config: config(name), name: name, relays: [relay])
  }

  func testAnInPersonSwapMakesVerifiedContactsWithEqualSafetyNumbers() throws {
    let ada = try create("Ada")
    let bob = try create("Bob")

    let added = try ada.addContact(card: bob.cardQrPayload(), mutual: true)
    _ = try bob.addContact(card: ada.cardLink(), mutual: true)

    XCTAssertEqual(
      added,
      Contact(
        memberId: bob.memberId(), name: "Bob", relays: [relay], relationship: .contact,
        trust: .verifiedInPerson))
    XCTAssertEqual(ada.contacts(), [added])
    XCTAssertEqual(
      try ada.safetyNumber(memberId: bob.memberId()),
      try bob.safetyNumber(memberId: ada.memberId()))
    XCTAssertNil(try ada.nextEvent())
    XCTAssertEqual(ada.name(), "Ada")
    XCTAssertEqual(ada.relays(), [relay])
  }

  func testAKeyDirectoryVouchesForAContactUntilTheSafetyNumberIsCompared() async throws {
    let ada = try create("Ada")
    let bob = try create("Bob")
    let directory = AccountDirectory(cards: ["bob-42": try bob.card()])

    let vouched = try await ada.addContact(account: "bob-42", from: directory)

    XCTAssertEqual(vouched.trust, .directoryVouched(directory: "Inner Swings", account: "bob-42"))
    XCTAssertEqual(vouched.relationship, .contact)
    try ada.markVerified(memberId: bob.memberId())
    XCTAssertEqual(ada.contacts().first?.trust, .verifiedInPerson)
  }

  func testALinkContactIsAnUnverifiedRequestThatCanBeBlockedAndUnblocked() throws {
    let ada = try create("Ada")
    let bob = try create("Bob")

    let added = try ada.addContact(card: bob.cardLink(), mutual: false)
    XCTAssertEqual(added.relationship, .outgoingRequest)
    XCTAssertEqual(added.trust, .unverified)
    XCTAssertFalse(try ada.sendText(memberId: bob.memberId(), text: "hello").isEmpty)

    try ada.block(memberId: bob.memberId())
    XCTAssertEqual(ada.blocked(), [BlockedMember(memberId: bob.memberId(), name: "Bob")])
    XCTAssertTrue(ada.contacts().isEmpty)
    try ada.unblock(memberId: bob.memberId())
    XCTAssertTrue(ada.blocked().isEmpty)
  }

  func testReopeningNeedsTheSamePassphraseAndOneClientPerDirectory() throws {
    let directory = home.appendingPathComponent("Ada").path
    XCTAssertFalse(messagingIdentityExists(storageDir: directory))
    var ada: MessagingClient? = try create("Ada")
    let memberId = ada!.memberId()
    XCTAssertTrue(messagingIdentityExists(storageDir: directory))

    XCTAssertThrowsError(try MessagingClient.open(config: config("Ada"))) { error in
      XCTAssertEqual(error as? MessagingError, .Busy)
    }
    ada = nil
    XCTAssertThrowsError(try MessagingClient.open(config: config("Ada", passphrase: "wrong"))) {
      error in
      XCTAssertEqual(error as? MessagingError, .WrongPassphrase)
    }
    XCTAssertEqual(try MessagingClient.open(config: config("Ada")).memberId(), memberId)
  }

  func testAFailedVaultWriteIsThrownToTheHost() throws {
    let ada = try create("Ada")
    let bob = try create("Bob")
    _ = try ada.addContact(card: bob.cardQrPayload(), mutual: true)
    let next = home.appendingPathComponent("Ada/directory.sealed")
    try FileManager.default.removeItem(at: next)
    try FileManager.default.createDirectory(at: next, withIntermediateDirectories: false)
    try Data().write(to: next.appendingPathComponent("blocker"))

    XCTAssertThrowsError(try ada.renameContact(memberId: bob.memberId(), name: "Robert")) {
      error in
      guard case .Storage(let message) = error as? MessagingError else {
        return XCTFail("expected a storage error, got \(error)")
      }
      XCTAssertFalse(message.isEmpty)
    }
  }

  func testUnknownIdsAndMalformedInputAreNamed() async throws {
    let ada = try create("Ada")

    XCTAssertThrowsError(try ada.sendText(memberId: "00", text: "hi")) { error in
      guard case .Unknown = error as? MessagingError else { return XCTFail("\(error)") }
    }
    XCTAssertThrowsError(try ada.join(link: "https://example.com/")) { error in
      guard case .Invalid = error as? MessagingError else { return XCTFail("\(error)") }
    }
    XCTAssertThrowsError(try ada.createInvite(groupId: "ab", mode: .public, expiresAtMs: 0)) {
      error in
      guard case .Unknown = error as? MessagingError else { return XCTFail("\(error)") }
    }
    do {
      try await ada.createGroup(name: "Birds", memberIds: [], relayUrl: "ws://localhost:1/ws")
      XCTFail("a group relay must be wss://")
    } catch MessagingError.Relay(let message) {
      XCTAssertTrue(message.contains("wss://"), message)
    }
    XCTAssertTrue(try ada.groups().isEmpty)
    XCTAssertTrue(try ada.invites().isEmpty)
    XCTAssertTrue(try ada.joins().isEmpty)
  }

  func testTheKeychainPassphraseIsMadeOnceAndReadBack() throws {
    let service = "app.pigeonwire.sdk-tests.\(UUID().uuidString)"
    defer { try? KeychainPassphrase.delete(service: service, account: "vault") }

    let first = try KeychainPassphrase.loadOrCreate(service: service, account: "vault")
    let second = try KeychainPassphrase.loadOrCreate(service: service, account: "vault")

    XCTAssertEqual(first, second)
    XCTAssertEqual(Data(base64Encoded: first)?.count, 32)
    try KeychainPassphrase.delete(service: service, account: "vault")
    XCTAssertNotEqual(
      try KeychainPassphrase.loadOrCreate(service: service, account: "vault"), first)
  }
}

private struct AccountDirectory: KeyDirectory {
  let name = "Inner Swings"
  let cards: [String: Data]

  func card(forAccount account: String) async throws -> Data {
    guard let card = cards[account] else { throw CocoaError(.fileNoSuchFile) }
    return card
  }
}
