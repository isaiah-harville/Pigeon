// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import PigeonClientSDK
import XCTest

// --8<-- [start:step]
/// What to show on either device. Read it when the screen opens, each time you have
/// read the events, and after your own calls.
func linkPrompt(on client: MessagingClient) throws -> String? {
  guard let link = try client.pendingLink() else { return nil }
  switch link.step {
  case .connecting: return "Connecting…"
  case .showCode(let code): return "Type \(code) on your other device"
  case .enterCode: return "Type the code that your other device shows"
  case .confirm: return "Link the device that calls itself \(link.name)?"
  case .finishing: return "Confirm on your other device"
  }
}

/// Whether the link worked, once `pendingLink` is empty on the new device.
func isLinked(_ client: MessagingClient) throws -> Bool {
  try client.linkedDevices().contains { $0.isThisDevice }
}
// --8<-- [end:step]

// --8<-- [start:confirm]
/// Called when the user tapped Link and passed Face ID or typed their passcode.
func confirm(_ link: PendingLink, on client: MessagingClient) throws {
  guard link.step == .confirm, let device = link.device else { return }
  try client.confirmLink(device: device)
}
// --8<-- [end:confirm]

// --8<-- [start:remove]
/// The devices that `device` linked itself, to ask which are still the user's.
func linked(by device: LinkedDevice, on client: MessagingClient) throws -> [LinkedDevice] {
  try client.linkedDevices().filter { $0.linkedBy == device.device }
}

/// Removes a lost device, and returns what to tell the user.
func remove(_ device: LinkedDevice, keeping kept: [LinkedDevice], on client: MessagingClient)
  throws -> [String]
{
  let done = try client.unlinkDevice(device: device.device, keep: kept.map(\.device))
  let names = try client.contacts().filter { done.notTold.contains($0.memberId) }.map(\.name)
  let groups = try client.groups().filter { done.stillInGroups.contains($0.groupId) }.map(\.name)
  return names.map { "\($0) may still write to the removed device" }
    + groups.map { "The removed device can still read \($0)" }
}
// --8<-- [end:remove]

// --8<-- [start:upgrade]
/// The line to show in a group's chat, or nil. Read it when the chat opens and each
/// time you have read the events.
func upgradeLine(for groupId: String, on client: MessagingClient) throws -> String? {
  let upgrade = try client.groupUpgrade(groupId: groupId)
  let names = { (ids: [String]) in
    let contacts = try client.contacts().map { ($0.memberId, $0.name) }
    let own = try client.linkedDevices().map { ($0.device, $0.name) }
    let known = Dictionary(contacts + own) { name, _ in name }
    return ids.map { known[$0] ?? "a device that is not in your contacts" }
      .joined(separator: ", ")
  }
  switch upgrade.step {
  case .notNeeded where upgrade.otherGroup != nil:
    return "This group took the place of an older one. Old messages are there."
  case .notNeeded, .notAllowed, .ready:
    return nil
  case .started where upgrade.waitingFor.isEmpty:
    return "A new group will take the place of this one."
  case .started:
    return "Waiting for the app of \(try names(upgrade.waitingFor))"
  case .upgraded where upgrade.onlyHere.isEmpty:
    return "A new group took the place of this one."
  case .upgraded:
    return "A new group took the place of this one, without \(try names(upgrade.onlyHere))"
  }
}
// --8<-- [end:upgrade]

final class LiveLinkingTests: XCTestCase {
  private static let ownDevices: Duration = .seconds(300)

  func testALinkedDeviceGetsMessagesUntilItIsRemoved() async throws {
    let environment = ProcessInfo.processInfo.environment
    guard let relay = environment["PIGEON_SDK_RELAY_URL"],
      let relayCA = environment["PIGEON_SDK_RELAY_CA"]
    else {
      throw XCTSkip("set PIGEON_SDK_RELAY_URL and PIGEON_SDK_RELAY_CA; scripts/e2e.sh --swift does")
    }
    let home = try temporaryHome()
    defer { try? FileManager.default.removeItem(at: home) }
    let host = { (name: String) async throws -> Host in
      let host = try Host(name: name, home: home, relays: [relay], relayCA: relayCA)
      try host.client.readLinkedDevices()
      try await host.goOnline()
      return host
    }
    let ada = try await host("Ada")
    let phone = try await host("Bob")
    let tablet = try await host("Bob's tablet")
    _ = try ada.client.addContact(card: phone.client.cardQrPayload(), mutual: true)
    _ = try phone.client.addContact(card: ada.client.cardQrPayload(), mutual: true)
    _ = try ada.client.sendText(memberId: phone.memberId, text: "one device")
    try await expectMessage("one device", on: phone)

    try await link(tablet, to: phone)
    XCTAssertEqual(try phone.client.linkedDevices().map(\.name), ["Bob", "Bob's tablet"])
    let phoneId = phone.memberId
    try await ada.waitUntil("Bob's second device", within: Self.ownDevices) {
      try Self.drain([ada, phone, tablet])
      return try ada.client.contacts().count == 2
    }
    let bob = try XCTUnwrap(ada.client.contacts().first { $0.memberId == phoneId })
    let person = try XCTUnwrap(ada.client.person(personId: bob.conversationId))
    XCTAssertEqual(person.devices.map(\.memberId), [phoneId, tablet.memberId])
    XCTAssertFalse(person.isVerified)
    XCTAssertNil(person.account)

    _ = try ada.client.sendText(memberId: phoneId, text: "two devices")
    for device in [phone, tablet] { try await expectMessage("two devices", on: device) }

    let lost = try XCTUnwrap(phone.client.linkedDevices().last)
    XCTAssertTrue(try linked(by: lost, on: phone.client).isEmpty)
    XCTAssertEqual(try remove(lost, keeping: [], on: phone.client), [])
    try await ada.waitUntil("the removal", within: Self.ownDevices) {
      try Self.drain([ada, phone, tablet])
      return try ada.client.person(personId: bob.conversationId)?.devices.count == 1
    }
    _ = try ada.client.sendText(memberId: phoneId, text: "one again")
    try await expectMessage("one again", on: phone)
    XCTAssertEqual(try tablet.recordedCount { Self.isMessage($0, "one again") }, 0)
  }

  /// The keys of the one the user has are in the host's key store, as an app's
  /// are in the Keychain. It has no camera, and moves to another device later.
  func testADeviceWithHostHeldKeysLinksOneThatScansItsCodeAndThenMoves() async throws {
    let environment = ProcessInfo.processInfo.environment
    guard let relay = environment["PIGEON_SDK_RELAY_URL"],
      let relayCA = environment["PIGEON_SDK_RELAY_CA"]
    else {
      throw XCTSkip("set PIGEON_SDK_RELAY_URL and PIGEON_SDK_RELAY_CA; scripts/e2e.sh --swift does")
    }
    let home = try temporaryHome()
    defer { try? FileManager.default.removeItem(at: home) }
    let seed = { Data((0..<32).map { _ in UInt8.random(in: .min ... .max) }) }
    let identity = SeededIdentity(seeds: [
      "identity.root.mldsa65.seed": seed(), "identity.mls.mldsa65.seed": seed(),
    ])
    let vault = { (name: String) in
      HostKeyedVault(
        storage: home.appendingPathComponent(name), vaultKey: seed(), identity: identity,
        relayCA: relayCA)
    }
    let mac = Host(name: "Bob", client: try vault("old").create(name: "Bob", relays: [relay]))
    let phone = try Host(name: "Bob's phone", home: home, relays: [relay], relayCA: relayCA)
    for device in [mac, phone] {
      try device.client.readLinkedDevices()
      try await device.goOnline()
    }

    try phone.client.scanLinkAsNew(scanned: mac.client.offerLinkAsExisting().text)
    try await finishLink(shownOn: phone, typedOn: mac, new: phone, old: mac)
    let devices = [mac.memberId, phone.memberId]
    XCTAssertEqual(try mac.client.linkedDevices().map(\.device), devices)

    let state = try mac.client.exportState()
    let moved = Host(name: "Bob", client: try vault("new").importState(state))
    try await moved.goOnline()
    XCTAssertEqual(try moved.client.linkedDevices().map(\.device), devices)
    _ = try moved.client.unlinkDevice(device: phone.memberId, keep: [])
    try await phone.waitUntil("its removal", within: Self.ownDevices) {
      try Self.drain([moved, phone])
      return try phone.client.linkedDevices().isEmpty
    }
  }

  private func link(_ new: Host, to old: Host) async throws {
    let offer = try new.client.offerLink()
    try old.client.scanLink(scanned: offer.text)
    try await finishLink(shownOn: old, typedOn: new, new: new, old: old)
  }

  private func finishLink(
    shownOn scanner: Host, typedOn scanned: Host, new: Host, old: Host
  ) async throws {
    let code = try await step(of: scanner, whileRunning: scanned) { step in
      guard case .showCode(let code) = step else { return nil }
      return code
    }
    _ = try await step(of: scanned, whileRunning: scanner) { $0 == .enterCode ? "" : nil }
    XCTAssertEqual(try linkPrompt(on: scanner.client), "Type \(code) on your other device")
    XCTAssertThrowsError(try scanned.client.enterLinkCode(code: "1111 1111 1111"))
    try scanned.client.enterLinkCode(code: code)
    _ = try await step(of: old, whileRunning: new) { $0 == .confirm ? "" : nil }
    try confirm(try XCTUnwrap(old.client.pendingLink()), on: old.client)
    try await new.waitUntil("the link", within: Self.ownDevices) {
      try Self.drain([new, old])
      return try isLinked(new.client)
    }
  }

  private func step(
    of host: Host, whileRunning other: Host, _ wanted: @escaping @Sendable (LinkStep) -> String?
  ) async throws -> String {
    try await host.waitUntil("the next step", within: Self.ownDevices) {
      try Self.drain([host, other])
      return try host.client.pendingLink().flatMap { wanted($0.step) } != nil
    }
    return try XCTUnwrap(host.client.pendingLink().flatMap { wanted($0.step) })
  }

  private static func drain(_ hosts: [Host]) throws {
    for host in hosts { _ = try host.recordedCount { _ in false } }
  }

  private func expectMessage(_ text: String, on host: Host) async throws {
    try await host.expect(text, within: Self.ownDevices) { Self.isMessage($0, text) }
  }

  private static func isMessage(_ body: EventBody, _ text: String) -> Bool {
    guard case .message(_, _, let got, _, _, _, _, _) = body else { return false }
    return got == text
  }
}
