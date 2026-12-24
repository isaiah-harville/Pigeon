// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import PigeonClientSDK
import XCTest

// --8<-- [start:turn-on]
/// Show the key once, on a screen that asks the user to write it down.
func newRecoveryKey(on client: MessagingClient) throws -> String {
  try client.createRecoveryKey()
}

/// Returns what is wrong with what the user typed back.
func confirm(_ typed: String, on client: MessagingClient) async throws -> String? {
  do {
    try client.confirmRecoveryKey(typed: typed)
  } catch MessagingError.Invalid(let message) {
    return message
  }
  while try await client.syncHistory().more {}
  return nil
}
// --8<-- [end:turn-on]

// --8<-- [start:restore]
/// What to ask the user, or what is wrong with the key.
func question(for typed: String, on client: MessagingClient) async throws -> String {
  do {
    let backup = try await client.findHistoryBackup(key: typed)
    guard let day = backup.backedUpAtMs else {
      return "This backup was never finished. Restore what is there?"
    }
    let date = Date(timeIntervalSince1970: Double(day) / 1000)
    return "Restore your messages up to \(date.formatted(date: .long, time: .omitted))?"
  } catch MessagingError.Invalid(let message) {
    return "Check what you typed: \(message)"
  } catch MessagingError.WrongRecoveryKey(let message) {
    return "This key does not open your backup: \(message)"
  } catch MessagingError.Unknown {
    return "There is no backup in this account."
  }
}

/// Called when the user agreed to the date.
func restore(with typed: String, on client: MessagingClient) async throws {
  _ = try await client.restoreHistory(key: typed)
  while try await client.syncHistory().more {}
}
// --8<-- [end:restore]

final class LiveRecoveryTests: XCTestCase {
  private var home: URL!
  private var server: DirectoryServer!

  override func setUpWithError() throws {
    home = try temporaryHome()
    server = try DirectoryServer()
  }

  override func tearDownWithError() throws {
    try? FileManager.default.removeItem(at: home)
  }

  func testARecoveryKeyBringsOldMessagesBackAfterEveryDeviceIsLost() async throws {
    let environment = ProcessInfo.processInfo.environment
    guard let relay = environment["PIGEON_SDK_RELAY_URL"],
      let relayCA = environment["PIGEON_SDK_RELAY_CA"]
    else {
      throw XCTSkip("set PIGEON_SDK_RELAY_URL and PIGEON_SDK_RELAY_CA; scripts/e2e.sh --swift does")
    }
    let store = BackupStore(account: "bob")
    let device = { [self] (name: String, account: String) async throws -> Host in
      let host = try Host(name: name, home: home, relays: [relay], relayCA: relayCA)
      try host.client.pinDirectory(directory: server.pinned)
      if account == "bob" { try host.client.useHistory(backupIn: store) }
      try await host.goOnline()
      try await signIn(host.client, to: server, as: account)
      return host
    }
    let ada = try await device("Ada", "ada")
    let phone = try await device("Bob's phone", "bob")
    let bobId = try await startChat(ada.client, with: "bob", on: server)
    _ = try await startChat(phone.client, with: "ada", on: server)
    for text in ["one", "two"] {
      _ = try await send(text, to: bobId, from: ada.client, server: server)
      try await phone.expect(text, within: .seconds(300)) { body in
        guard case .message(_, _, text, _, _, _, _, _) = body else { return false }
        return true
      }
    }
    let shown = try newRecoveryKey(on: phone.client)
    let mistake = try await confirm(String(shown.dropLast()), on: phone.client)
    XCTAssertNotNil(mistake)
    let none = try await confirm(shown.lowercased(), on: phone.client)
    XCTAssertNil(none)
    phone.client.close()
    try FileManager.default.removeItem(at: home.appendingPathComponent(phone.name))

    let tablet = try await device("Bob's tablet", "bob")
    let asked = try await question(for: shown, on: tablet.client)
    XCTAssertTrue(asked.hasPrefix("Restore your messages up to"), asked)
    try await restore(with: shown, on: tablet.client)
    XCTAssertEqual(try texts(tablet), ["one", "two"])
    XCTAssertTrue(try tablet.client.contacts().isEmpty, "it trusts nobody")

    try tablet.client.turnOffRecovery()
    while try await tablet.client.syncHistory().more {}
    let left = await store.entries
    XCTAssertTrue(left.isEmpty)
    let refused = try await question(for: shown, on: tablet.client)
    XCTAssertTrue(refused.hasPrefix("This key does not open"), refused)
    XCTAssertEqual(try texts(tablet), ["one", "two"])
  }

  private func texts(_ host: Host) throws -> [String] {
    try host.client.historyConversations()
      .flatMap { try host.client.historyMessages(conversation: $0, before: nil, limit: 50) }
      .compactMap { message in
        guard case .text(let text, _, _, _, _, _) = message.body else { return nil }
        return text
      }
  }
}
