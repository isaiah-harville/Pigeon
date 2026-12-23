// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import PigeonClientSDK
import XCTest

// The device directory guide (crates/pigeon-client/docs/directory.md) shows the
// marked sections of this file.

// --8<-- [start:sign-in]
func signIn(
  _ client: MessagingClient, to server: some AccountServer, as account: String
) async throws {
  try client.setAccount(account: account)
  try await server.putCard(client.card(), account: account)
  _ = try client.applyDeviceList(signedList: await server.deviceList(of: account))
}
// --8<-- [end:sign-in]

// --8<-- [start:chat]
func startChat(
  _ client: MessagingClient, with account: String, on server: some AccountServer
) async throws -> String {
  let list = try await server.deviceList(of: account)
  let person = try client.applyDeviceList(signedList: list)
  return try client.addPerson(personId: person.personId).personId
}

func send(
  _ text: String, to personId: String, from client: MessagingClient, server: some AccountServer
) async throws -> String {
  await refresh(try client.listsToRefresh(id: personId), for: client, from: server)
  return try client.sendText(memberId: personId, text: text)
}

func refresh(
  _ accounts: [DirectoryAccount], for client: MessagingClient, from server: some AccountServer
) async {
  for account in accounts {
    do {
      let list = try await server.deviceList(of: account.account)
      _ = try client.applyDeviceList(signedList: list)
    } catch MessagingError.Outdated {
      continue
    } catch {
      print("the device list was not refreshed: \(error)")
    }
  }
}
// --8<-- [end:chat]

/// A person with two devices against a real relay, while a third device is added
/// and one is dropped. `scripts/e2e.sh --swift` runs it.
final class LivePersonTests: XCTestCase {
  /// A copy between a person's own devices waits up to 30 seconds for each
  /// envelope.
  private static let ownDevices: Duration = .seconds(180)

  func testAPersonWithTwoDevicesChatsWhileOneIsAddedAndOneIsDropped() async throws {
    let environment = ProcessInfo.processInfo.environment
    guard let relay = environment["PIGEON_SDK_RELAY_URL"],
      let relayCA = environment["PIGEON_SDK_RELAY_CA"]
    else {
      throw XCTSkip("set PIGEON_SDK_RELAY_URL and PIGEON_SDK_RELAY_CA; scripts/e2e.sh --swift does")
    }
    let home = try temporaryHome()
    defer { try? FileManager.default.removeItem(at: home) }
    let server = try DirectoryServer()
    let device = { (name: String, account: String) async throws -> Host in
      let host = try Host(name: name, home: home, relays: [relay], relayCA: relayCA)
      let (client, publicKey) = (host.client, server.key.publicKey.rawRepresentation)
      // --8<-- [start:pin]
      try client.pinDirectory(
        directory: PinnedDirectory(name: "Example Accounts", keys: [publicKey]))
      // --8<-- [end:pin]
      try await host.goOnline()
      try await signIn(client, to: server, as: account)
      return host
    }
    let ada = try await device("Ada", "ada")
    let phone = try await device("Bob's phone", "bob")
    let laptop = try await device("Bob's laptop", "bob")
    await update([phone], from: server)
    let bobId = try await startChat(ada.client, with: "bob", on: server)
    let adaId = try await startChat(phone.client, with: "ada", on: server)
    _ = try await startChat(laptop.client, with: "ada", on: server)

    _ = try await send("to both", to: bobId, from: ada.client, server: server)
    try await expectMessage("to both", from: adaId, on: [phone, laptop])
    _ = try await send("from the phone", to: adaId, from: phone.client, server: server)
    try await expectMessage("from the phone", from: bobId, on: [ada])
    try await laptop.expect("this user's copy", within: Self.ownDevices) { body in
      guard case .person(.ownDevice(_, adaId, .message(_, "from the phone", _, _, _, _))) = body
      else { return false }
      return true
    }

    let group = try await createGroup(ada, with: phone, relay: relay)
    try await expectGroup(group, of: [ada, phone, laptop])
    _ = try phone.client.sendGroupText(groupId: group, text: "hello, birds")
    try await expectGroupText("hello, birds", from: bobId, on: [ada, laptop])

    let tablet = try await device("Bob's tablet", "bob")
    _ = try await startChat(tablet.client, with: "ada", on: server)
    await update([ada, phone, laptop], from: server)
    try await expectGroup(group, of: [ada, phone, laptop, tablet])
    try await expectChange(.joined, of: tablet, on: ada)
    _ = try await send("to all three", to: bobId, from: ada.client, server: server)
    try await expectMessage("to all three", from: adaId, on: [phone, laptop, tablet])

    try await server.drop(laptop.memberId, account: "bob")
    await update([ada, phone, tablet], from: server)
    try await expectGroup(group, of: [ada, phone, tablet])
    try await expectChange(.removed, of: laptop, on: ada)
    _ = try await send("without the laptop", to: bobId, from: ada.client, server: server)
    _ = try ada.client.sendGroupText(groupId: group, text: "a smaller group")
    try await expectMessage("without the laptop", from: adaId, on: [phone, tablet])
    try await expectGroupText("a smaller group", from: adaId, on: [phone, tablet])
    let late = try laptop.recordedCount { body in
      switch body {
      case .message(_, _, "without the laptop", _, _, _, _, _): true
      case .groupMessage(_, _, _, "a smaller group", _, _, _): true
      default: false
      }
    }
    XCTAssertEqual(late, 0, "a dropped device gets nothing")
  }

  /// What the app does when its server says that Bob's list changed.
  private func update(_ hosts: [Host], from server: DirectoryServer) async {
    let bob = DirectoryAccount(directory: DirectoryServer.name, account: "bob")
    for host in hosts { await refresh([bob], for: host.client, from: server) }
  }

  private func createGroup(_ owner: Host, with member: Host, relay: String) async throws -> String {
    let memberId = member.memberId
    try await owner.waitUntil("an open chat", within: Self.ownDevices) {
      try owner.client.contacts().contains { $0.memberId == memberId && $0.chatOpen }
    }
    try await owner.client.createGroup(name: "Birds", memberIds: [memberId], relayUrl: relay)
    try await owner.waitUntil("the group") { try owner.client.groups().count == 1 }
    return try XCTUnwrap(owner.client.groups().first).groupId
  }

  private func expectGroup(_ groupId: String, of hosts: [Host]) async throws {
    let members = Set(hosts.map(\.memberId))
    for host in hosts {
      try await host.waitUntil("a group of \(hosts.count) devices", within: Self.ownDevices) {
        let group = try host.client.groups().first { $0.groupId == groupId }
        guard let group, Set(group.members) == members else { return false }
        return group.persons.count == 2 && group.persons.allSatisfy(\.isConfirmed)
      }
    }
  }

  private func expectMessage(_ text: String, from personId: String, on hosts: [Host]) async throws {
    for host in hosts {
      try await host.expect(text, within: Self.ownDevices) { body in
        guard case .message(let from, _, text, _, _, _, _, _) = body else { return false }
        return from.conversationId == personId
      }
    }
  }

  private func expectGroupText(
    _ text: String, from personId: String, on hosts: [Host]
  ) async throws {
    for host in hosts {
      try await host.expect(text, within: Self.ownDevices) { body in
        guard case .groupMessage(_, let from, _, text, _, _, _) = body else { return false }
        return from.author() == personId
      }
    }
  }

  private func expectChange(
    _ change: GroupDeviceChange, of device: Host, on host: Host
  ) async throws {
    let deviceId = device.memberId
    try await host.expect("the notice: \(change)", within: Self.ownDevices) { body in
      guard case .person(.groupDeviceChanged(_, _, deviceId, change, _)) = body else {
        return false
      }
      return true
    }
  }
}
