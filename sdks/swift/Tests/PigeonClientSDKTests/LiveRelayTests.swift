// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import PigeonClientSDK
import XCTest

/// Three SDK clients against a real pigeon-relay behind the harness's
/// X25519MLKEM768 TLS proxy. `scripts/e2e.sh --swift` starts the relay and
/// sets `PIGEON_SDK_RELAY_URL` and `PIGEON_SDK_RELAY_CA`; without them the
/// test is skipped.
final class LiveRelayTests: XCTestCase {
  private static let week: Int64 = 7 * 24 * 60 * 60 * 1000

  func testTwoClientsChatOneToOneAndInAGroupThatAThirdJoinsByLink() async throws {
    let environment = ProcessInfo.processInfo.environment
    guard let relay = environment["PIGEON_SDK_RELAY_URL"],
      let relayCA = environment["PIGEON_SDK_RELAY_CA"]
    else {
      throw XCTSkip("set PIGEON_SDK_RELAY_URL and PIGEON_SDK_RELAY_CA; scripts/e2e.sh --swift does")
    }
    let home = try temporaryHome()
    defer { try? FileManager.default.removeItem(at: home) }
    let host = { (name: String) in
      try Host(name: name, home: home, relays: [relay], relayCA: relayCA)
    }
    let ada = try host("Ada")
    let bob = try host("Bob")
    let (adaId, bobId) = (ada.memberId, bob.memberId)

    _ = try ada.client.addContact(card: bob.client.cardQrPayload(), mutual: true)
    _ = try bob.client.addContact(card: ada.client.cardQrPayload(), mutual: true)
    try await ada.goOnline()
    try await bob.goOnline()

    let hello = try ada.client.sendText(memberId: bobId, text: "hello from Swift")
    let firstMessage = try await bob.expect("Ada's first message") { body in
      guard case .message(let from, let id, let text, let request, _, _, _, _) = body else {
        return false
      }
      return from.memberId == adaId && id == hello && text == "hello from Swift" && !request
    }
    try await ada.expect("the relay stored Ada's message") { body in
      if case .sent(let id) = body { return id == hello }
      return false
    }
    try await ada.expect("Bob's delivery receipt") { body in
      if case .delivered(let to, let id) = body { return to.memberId == bobId && id == hello }
      return false
    }
    let replyId = try bob.client.sendText(memberId: adaId, text: "hello back")
    let reply = try await ada.expect("Bob's reply") { body in
      guard case .message(let from, let id, let text, _, _, _, _, _) = body else { return false }
      return from.name == "Bob" && id == replyId && text == "hello back"
    }
    print("SDK 1:1 first message \(firstMessage), reply \(reply)")
    try await sendAPhoto(from: ada, to: bob, home: home)

    try await ada.client.createGroup(name: "Birds", memberIds: [bobId], relayUrl: relay)
    try await ada.expect("the group Ada created") { body in
      guard case .groupCreated(_, let name, let owner) = body else { return false }
      return name == "Birds" && owner == adaId
    }
    let group = try XCTUnwrap(ada.client.groups().first?.groupId)
    try await bob.expect("Bob joined the group") { body in
      if case .groupCreated(let id, _, _) = body { return id == group }
      return false
    }
    let welcome = try ada.client.sendGroupText(groupId: group, text: "welcome, Bob")
    try await bob.expect("Ada's group text") { body in
      guard case .groupMessage(let id, let from, _, let text, _, _, _) = body else { return false }
      return id == group && from.memberId == adaId && text == "welcome, Bob"
    }
    try await ada.expect("Bob's group receipt") { body in
      body == .groupDelivered(groupId: group, messageId: welcome, delivered: 1, intended: 1)
    }

    let invite = try ada.client.createInvite(
      groupId: group, mode: .public,
      expiresAtMs: Int64(Date().timeIntervalSince1970 * 1000) + Self.week)
    XCTAssertEqual(invite.groupId, group)
    let cy = try host("Cy")
    let cyId = cy.memberId
    try await cy.goOnline()
    let asked = try cy.client.join(link: invite.link)
    XCTAssertEqual(asked.progress, .pending)
    let linkJoin = try await cy.expect("Cy joined by link") { body in
      if case .groupCreated(let id, _, _) = body { return id == group }
      return false
    }
    _ = try cy.client.sendGroupText(groupId: group, text: "thanks for the link")
    for member in [ada, bob] {
      try await member.expect("Cy's group text") { body in
        guard case .groupMessage(let id, let from, _, let text, _, _, _) = body else {
          return false
        }
        return id == group && from.memberId == cyId && text == "thanks for the link"
      }
    }
    print("SDK join by link to joined \(linkJoin)")

    let members = try Set(ada.client.group(groupId: group).members)
    XCTAssertEqual(members, [adaId, bobId, cyId])
    XCTAssertEqual(try cy.client.joins().first?.progress, .joined)
    XCTAssertTrue(try cy.client.contacts().isEmpty, "a member by link is not a contact")
  }

  /// Bob receives the photo Ada sends and fetches the same bytes.
  private func sendAPhoto(from ada: Host, to bob: Host, home: URL) async throws {
    let client = ada.client
    let contact = try XCTUnwrap(client.contacts().first { $0.memberId == bob.memberId })
    let bytes = Data((0..<300_000).map { UInt8($0 % 251) })
    let file = home.appendingPathComponent("beach.jpg")
    try bytes.write(to: file)
    // --8<-- [start:attachment]
    let transfer = AttachmentTransfer()
    let shown = Task {
      for await progress in transfer.progress {
        print("\(progress.done) of \(progress.total) bytes")
      }
    }
    let photo = try await client.uploadAttachment(
      memberId: contact.memberId, path: file.path,
      metadata: AttachmentMetadata(mediaType: "image/jpeg", fileName: "beach.jpg"),
      transfer: transfer)
    let photoId = try client.sendMessage(
      memberId: contact.memberId, text: "the beach", attachments: [photo])
    // --8<-- [end:attachment]
    await shown.value
    try await bob.expect("the photo") { body in
      guard case .message(_, let id, _, _, _, _, _, let attachments) = body else { return false }
      return id == photoId && attachments == [photo]
    }
    let saved = home.appendingPathComponent("saved.jpg")
    try await bob.client.fetchAttachment(attachment: photo, path: saved.path)
    XCTAssertEqual(try Data(contentsOf: saved), bytes)
  }

  func testASuspendedClientReceivesThroughTheSpoolExactlyOnce() async throws {
    let environment = ProcessInfo.processInfo.environment
    guard let relay = environment["PIGEON_SDK_RELAY_URL"],
      let relayCA = environment["PIGEON_SDK_RELAY_CA"]
    else {
      throw XCTSkip("set PIGEON_SDK_RELAY_URL and PIGEON_SDK_RELAY_CA; scripts/e2e.sh --swift does")
    }
    let home = try temporaryHome()
    defer { try? FileManager.default.removeItem(at: home) }
    let ada = try Host(name: "Ada", home: home, relays: [relay], relayCA: relayCA)
    let bob = try Host(name: "Bob", home: home, relays: [relay], relayCA: relayCA)
    let (adaId, bobId) = (ada.memberId, bob.memberId)
    _ = try ada.client.addContact(card: bob.client.cardQrPayload(), mutual: true)
    _ = try bob.client.addContact(card: ada.client.cardQrPayload(), mutual: true)
    try await ada.goOnline()
    try await bob.goOnline()
    _ = try ada.client.sendText(memberId: bobId, text: "before the pause")
    try await bob.expect("Ada's first message") { body in
      guard case .message(_, _, let text, _, _, _, _, _) = body else { return false }
      return text == "before the pause"
    }
    let delivery = BackgroundDelivery(
      directory: home.appendingPathComponent("bob-wake", isDirectory: true),
      keychainService: "pigeon-sdk-tests-\(UUID().uuidString)", keychainAccessGroup: nil)
    defer { try? delivery.disable(applyingTo: bob.client) }
    let deviceToken = Data(repeating: 0xa1, count: 32)
    // --8<-- [start:enable]
    try bob.client.setPushToken(deviceToken)
    try delivery.enable(for: bob.client)
    // --8<-- [end:enable]
    bob.client.stop()

    let texts = ["while Bob was suspended", "and again"]
    for text in texts {
      let id = try ada.client.sendText(memberId: bobId, text: text)
      try await ada.expect("the relay stored \(text)") { body in
        if case .sent(let sent) = body { return sent == id }
        return false
      }
    }
    let drained = await delivery.drain(budget: .seconds(10))
    XCTAssertEqual(drained, WakeDrain(spooled: 2, unreachable: []))
    // --8<-- [start:resume]
    let applied = try delivery.receiveSpooled(into: bob.client)
    try await bob.goOnline()
    // --8<-- [end:resume]
    XCTAssertEqual(applied, SpoolDrain(applied: 2, kept: 0))
    for text in texts {
      try await bob.expect(text) { body in
        guard case .message(let from, _, let said, _, _, _, _, _) = body else { return false }
        return from.memberId == adaId && said == text
      }
    }
    try await ada.expect("Bob's receipts") { body in
      if case .delivered(let to, _) = body { return to.memberId == bobId }
      return false
    }

    let again = await delivery.drain(budget: .seconds(3))
    XCTAssertEqual(again, WakeDrain(spooled: 0, unreachable: []))
    XCTAssertEqual(try delivery.receiveSpooled(into: bob.client), SpoolDrain(applied: 0, kept: 0))
    for text in texts {
      XCTAssertEqual(
        try bob.recordedCount { body in
          guard case .message(_, _, let said, _, _, _, _, _) = body else { return false }
          return said == text
        }, 1, text)
    }
  }
}
