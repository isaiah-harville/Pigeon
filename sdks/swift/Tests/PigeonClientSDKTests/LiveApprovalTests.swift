// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import PigeonClientSDK
import XCTest

// --8<-- [start:ask]
func askForOldMessages(on client: MessagingClient) throws {
  try client.askForOldMessages(name: "Bob's tablet", model: "Tablet")
}

/// What the new device shows after `HistoryCodeReady`.
func codesToShow(on client: MessagingClient) throws -> [String] {
  try client.historyCodes().compactMap { code in
    code.code.map { "On \(code.name), approve this device if it shows \($0)" }
  }
}
// --8<-- [end:ask]

// --8<-- [start:approve]
/// Called when the user taps Approve on a prompt that showed `prompt.code`.
func approve(
  _ prompt: DeviceApproval, on client: MessagingClient, account: String,
  server: some AccountServer
) async throws {
  guard let code = prompt.code else { return }
  do {
    try client.approveHistory(device: prompt.device, code: code)
  } catch MessagingError.DeviceListTooOld {
    _ = try client.applyDeviceList(signedList: await server.deviceList(of: account))
    try client.approveHistory(device: prompt.device, code: code)
  }
}
// --8<-- [end:approve]

final class LiveApprovalTests: XCTestCase {
  private static let ownDevices: Duration = .seconds(300)
  private static let old = ["one", "two", "three"]

  private var home: URL!
  private var server: DirectoryServer!

  override func setUpWithError() throws {
    home = try temporaryHome()
    server = try DirectoryServer()
  }

  override func tearDownWithError() throws {
    try? FileManager.default.removeItem(at: home)
  }

  func testOnlyTheApprovedDeviceGetsOldMessagesThoughBothRestart() async throws {
    let environment = ProcessInfo.processInfo.environment
    guard let relay = environment["PIGEON_SDK_RELAY_URL"],
      let relayCA = environment["PIGEON_SDK_RELAY_CA"]
    else {
      throw XCTSkip("set PIGEON_SDK_RELAY_URL and PIGEON_SDK_RELAY_CA; scripts/e2e.sh --swift does")
    }
    let device = { [self] (name: String, account: String) async throws -> Host in
      let host = try Host(name: name, home: home, relays: [relay], relayCA: relayCA)
      try prepare(host)
      try await host.goOnline()
      try await signIn(host.client, to: server, as: account)
      return host
    }
    let ada = try await device("Ada", "ada")
    var phone = try await device("Bob's phone", "bob")
    let bobId = try await startChat(ada.client, with: "bob", on: server)
    let adaId = try await startChat(phone.client, with: "ada", on: server)
    for text in Self.old {
      _ = try await send(text, to: bobId, from: ada.client, server: server)
      try await expectMessage(text, on: phone)
    }

    var tablet = try await device("Bob's tablet", "bob")
    let ghost = try await device("Someone else's device", "bob")
    let laptop = try await device("Bob's laptop", "bob")
    let added = [tablet, ghost, laptop]
    let bob = DirectoryAccount(directory: DirectoryServer.name, account: "bob")
    for host in [ada, phone] + added { await refresh([bob], for: host.client, from: server) }
    for host in added {
      _ = try await startChat(host.client, with: "ada", on: server)
      try askForOldMessages(on: host.client)
    }

    try await expectPrompts(from: added, on: phone)
    for host in added {
      try await host.expect("a code", within: Self.ownDevices) { body in
        guard case .person(.historyCodeReady) = body else { return false }
        return true
      }
    }
    let prompts = try phone.client.pendingApprovals()
    let wanted = try XCTUnwrap(prompts.first { $0.device == tablet.memberId })
    let fake = try XCTUnwrap(prompts.first { $0.device == ghost.memberId })
    let code = try XCTUnwrap(wanted.code)
    XCTAssertEqual([wanted.name, wanted.model], [fake.name, fake.model])
    XCTAssertTrue(try codesToShow(on: tablet.client).contains { $0.hasSuffix(code) })
    XCTAssertFalse(try codesToShow(on: ghost.client).contains { $0.hasSuffix(code) })
    XCTAssertThrowsError(try phone.client.approveHistory(device: fake.device, code: code))
    try phone.client.declineHistory(device: laptop.memberId)
    try await approve(wanted, on: phone.client, account: "bob", server: server)

    XCTAssertEqual(try phone.client.historyTransfers().map(\.isFinished), [false])
    phone = try await restart(phone, relayCA: relayCA)
    tablet = try await restart(tablet, relayCA: relayCA)
    let (sender, receiver) = (phone, tablet)
    try await receiver.waitUntil("the old messages", within: Self.ownDevices) {
      _ = try sender.recordedCount { _ in false }
      _ = try receiver.recordedCount { _ in false }
      let transfers = try receiver.client.historyTransfers()
      return transfers.contains {
        $0.direction == .receiving && $0.isFinished && $0.messages == UInt64(Self.old.count)
      }
    }
    _ = try await send("a later one", to: bobId, from: ada.client, server: server)
    for host in [tablet, ghost, laptop] { try await expectMessage("a later one", on: host) }

    XCTAssertEqual(try texts(tablet, with: adaId), Self.old + ["a later one"])
    XCTAssertEqual(try texts(ghost, with: adaId), ["a later one"])
    XCTAssertEqual(try texts(laptop, with: adaId), ["a later one"])
    let left = try phone.client.pendingApprovals()
    XCTAssertEqual(left.first { $0.device == ghost.memberId }?.status, .waiting)
    XCTAssertEqual(left.first { $0.device == laptop.memberId }?.status, .notNow)
    XCTAssertEqual(left.count, 2)
  }

  private func prepare(_ host: Host) throws {
    try host.client.pinDirectory(directory: server.pinned)
    try host.client.useHistory(option: .thisDevice)
  }

  private func restart(_ host: Host, relayCA: String) async throws -> Host {
    host.client.close()
    let config = MessagingConfig(
      storageDir: home.appendingPathComponent(host.name).path,
      passphrase: "pigeon SDK test passphrase", relayCaFile: relayCA)
    let reopened = Host(name: host.name, client: try MessagingClient.open(config: config))
    try prepare(reopened)
    try await reopened.goOnline()
    return reopened
  }

  /// The new devices record their events meanwhile, as open apps do.
  private func expectPrompts(from added: [Host], on phone: Host) async throws {
    let count = added.count
    try await phone.waitUntil("\(count) prompts", within: Self.ownDevices) {
      for host in added { _ = try host.recordedCount { _ in false } }
      let told = try phone.recordedCount { body in
        guard case .person(.historyApprovalWanted) = body else { return false }
        return true
      }
      let prompts = try phone.client.pendingApprovals()
      return told == count && prompts.count == count && prompts.allSatisfy { $0.code != nil }
    }
  }

  private func expectMessage(_ text: String, on host: Host) async throws {
    try await host.expect(text, within: Self.ownDevices) { body in
      guard case .message(_, _, text, _, _, _, _, _) = body else { return false }
      return true
    }
  }

  private func texts(_ host: Host, with personId: String) throws -> [String] {
    let chats = try host.client.historyConversations()
    let messages = try chats.flatMap {
      try host.client.historyMessages(conversation: $0, before: nil, limit: 50)
    }
    return messages.compactMap { message in
      guard case .text(let text, _, _, _, _, _) = message.body else { return nil }
      return text
    }
  }
}
