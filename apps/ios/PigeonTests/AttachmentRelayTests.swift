import CryptoKit
import Foundation
import PigeonClientSDK
import PigeonFFI
import XCTest

@testable import Pigeon

/// The relay in an attachment pointer is the sender's claim. The app fetches
/// only from relays where ADR 0011 puts attachments, so a contact cannot make
/// it connect to a server of theirs.
extension SessionCoreIntegrationTests {
  private static let settings = [
    "pigeon.relay.urls", "pigeon.relay.disabled", "pigeon.relay.dropped",
  ]

  private func withRelays(
    _ urls: [String], _ body: (SessionManager, CorePeerFixture) throws -> Void
  ) throws {
    let saved = Self.settings.map { UserDefaults.standard.object(forKey: $0) }
    RelaySettings.droppedRelays = DroppedRelays()
    setRelays(urls)
    let fixture = try makeFixture()
    defer {
      fixture.manager.attachmentTransfers.cancelAll()
      wipeStoreFamily(fixture.store)
      for (key, value) in zip(Self.settings, saved) {
        UserDefaults.standard.set(value, forKey: key)
      }
    }
    try fixture.manager.attachStore(fixture.store)
    try body(fixture.manager, makeCorePeer(seedByte: 93))
  }

  private func entries(_ urls: [String]) -> [RelayEntry] {
    urls.compactMap(URL.init(string:)).map { RelayEntry(url: $0, enabled: true) }
      + [RelayEntry(url: RelaySettings.recommendedURL, enabled: false)]
  }

  private func setRelays(_ urls: [String]) { RelaySettings.setEntries(entries(urls)) }

  private func attachment(on relayURL: String) throws -> MessageAttachment {
    let sealer = try PigeonAttachmentSealer(size: 3)
    _ = try sealer.seal(index: 0, plaintext: Data("abc".utf8))
    let encoded = try sealer.pointer(
      relayUrl: relayURL,
      description: AttachmentDescription(
        mediaType: "image/jpeg", fileName: nil, width: 4, height: 3, durationMs: 0,
        thumbnail: Data()))
    return MessageAttachment(received: try PigeonAttachmentPointer(encoded: encoded))
  }

  /// Fetches a 1:1 attachment on `relayURL`; returns whether the app connects.
  private func fetches(
    from relayURL: String, _ manager: SessionManager, _ peer: CorePeerFixture
  ) throws -> Bool {
    let attachment = try attachment(on: relayURL)
    var message = ChatMessage(mine: false, text: "")
    message.attachments = [attachment]
    XCTAssertTrue(manager.record(message, for: peer.memberID))
    manager.fetchAttachment(
      attachment, at: .direct(contactID: peer.memberID, messageID: message.id))
    let state = manager.conversationStore.message(id: message.id, for: peer.memberID)?
      .attachments.first?.state
    let active = manager.attachmentTransfers.isActive(attachment.id)
    XCTAssertEqual(state, active ? .remote : .missing)
    return active
  }

  func testAnAttachmentIsFetchedOnlyFromThisDevicesRelays() throws {
    try withRelays(["wss://mine.relay.invalid/ws"]) { manager, peer in
      XCTAssertTrue(try fetches(from: "wss://mine.relay.invalid/ws", manager, peer))
      XCTAssertTrue(try fetches(from: "wss://MINE.relay.invalid:443", manager, peer))
      XCTAssertFalse(try fetches(from: "wss://sender.example.invalid/ws", manager, peer))
      XCTAssertFalse(try fetches(from: "wss://mine.relay.invalid:8443/ws", manager, peer))
      XCTAssertFalse(try fetches(from: "ws://mine.relay.invalid/ws", manager, peer))
    }
  }

  func testAnAttachmentSentBeforeARelayMoveIsStillFetched() throws {
    try withRelays(["wss://old.relay.invalid/ws"]) { manager, peer in
      manager.setRelayEntries(entries(["wss://new.relay.invalid/ws"]))
      XCTAssertTrue(try fetches(from: "wss://old.relay.invalid/ws", manager, peer))

      let old = try XCTUnwrap(URL(string: "wss://old.relay.invalid/ws"))
      XCTAssertTrue(manager.relayDrained(old), "no contact is owed the new card")
      XCTAssertEqual(manager.drainingRelayURLs, [])
      XCTAssertTrue(try fetches(from: "wss://old.relay.invalid/ws", manager, peer))
    }
  }

  func testAGroupAttachmentIsFetchedOnlyFromTheGroupsRelays() throws {
    try withRelays(["wss://mine.relay.invalid/ws"]) { manager, _ in
      let group = groupState(name: "Birds", revision: 1)
      manager.applyCoreSnapshot(
        PigeonCoreSnapshot(
          checkpointGeneration: manager.coreSnapshotGeneration + 1, groups: [group]))
      let location = AttachmentLocation.group(groupID: group.groupID, entryID: "entry")

      XCTAssertTrue(manager.holdsAttachments(relayURL: "wss://relay.example", at: location))
      XCTAssertFalse(
        manager.holdsAttachments(relayURL: "wss://mine.relay.invalid/ws", at: location))

      manager.rememberFormerRelays(changedBy: [(group.groupID, "wss://next.example")])
      let kept = try JSONDecoder().decode(
        GroupConversation.self,
        from: JSONEncoder().encode(try XCTUnwrap(manager.groupConversations[group.groupID])))
      manager.groups = []
      manager.groupConversations[group.groupID] = kept
      XCTAssertTrue(
        manager.holdsAttachments(relayURL: "wss://relay.example", at: location),
        "attachments stay where they were when the group changes its relay")
    }
  }
}
