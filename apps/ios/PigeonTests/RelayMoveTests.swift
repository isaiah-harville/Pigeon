import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

extension SessionCoreIntegrationTests {
  private func cardUpdate(
    from peer: CorePeerFixture, contact: Contact, relays: [String], issuedAt: UInt64,
    eventID: String, card: Data? = nil
  ) throws -> PigeonCoreEvent {
    let moved = try PigeonContactCard(
      rootPublicKey: peer.identity.rootPublicKey, name: "Renamed", relayURLs: relays)
    return PigeonCoreEvent(
      id: eventID,
      body: .directApplicationReceived(
        PigeonDirectApplicationReceivedEvent(
          senderIdentity: peer.identity.rootPublicKey,
          senderMemberID: contact.id,
          application: PigeonDirectApplication(
            id: UUID().uuidString,
            body: .contactCardUpdate(
              card: card ?? moved.encoded, issuedAtMilliseconds: issuedAt)))))
  }

  func testCardUpdateMovesDeliveryAndKeepsNameTrustAndRelationship() throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    let peer = try makeCorePeer(seedByte: 71)
    let before = try fixture.manager.establishChat(with: peer)

    try fixture.manager.absorbCoreEvents([
      try cardUpdate(
        from: peer, contact: before, relays: ["wss://new.relay.example/ws"], issuedAt: 10,
        eventID: "move-1")
    ])

    let after = try XCTUnwrap(fixture.manager.contacts.first { $0.id == before.id })
    XCTAssertEqual(after.relayURLs, [URL(string: "wss://new.relay.example/ws")!])
    XCTAssertEqual(after.displayName, before.displayName)
    XCTAssertEqual(after.verifiedInPerson, before.verifiedInPerson)
    XCTAssertEqual(after.requestState, before.requestState)
    XCTAssertEqual(after.cardIssuedAt, 10)
    let snapshot = try XCTUnwrap(fixture.manager.coreClient?.stateSnapshot())
    XCTAssertTrue(snapshot.pendingEvents.isEmpty)
    XCTAssertEqual(snapshot.pendingOutbound.count, 1, "the update's receipt")

    try fixture.manager.absorbCoreEvents([
      try cardUpdate(
        from: peer, contact: before, relays: ["wss://old.relay.example/ws"], issuedAt: 5,
        eventID: "move-late")
    ])
    XCTAssertEqual(
      fixture.manager.contacts.first { $0.id == before.id }?.relayURLs,
      [URL(string: "wss://new.relay.example/ws")!],
      "an older update does not move the contact back")
  }

  func testCardUpdateNamingSomeoneElseChangesNothing() throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    let peer = try makeCorePeer(seedByte: 72)
    let other = try makeCorePeer(seedByte: 73, relayURLs: ["wss://other.relay.example/ws"])
    let before = try fixture.manager.establishChat(with: peer)

    XCTAssertFalse(
      try fixture.manager.absorbContactCardUpdate(
        other.card.card.encoded, issuedAt: 10, from: before))
    XCTAssertEqual(fixture.manager.contacts.first { $0.id == before.id }, before)
  }

  func testRelayMoveSendsTheCardToEveryContact() throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    let peer = try makeCorePeer(seedByte: 74)
    _ = try fixture.manager.establishChat(with: peer)
    let myMemberID = try XCTUnwrap(fixture.manager.myMemberID)
    _ = try peer.client.execute(
      PigeonCoreCommand(
        id: "peer-accepts",
        body: .setPairwiseRelationship(
          PigeonSetPairwiseRelationship(memberID: myMemberID, relationship: .contact))))
    let core = try XCTUnwrap(fixture.manager.coreClient)
    let pending = try core.stateSnapshot().pendingOutbound.count
    let saved = UserDefaults.standard.object(forKey: "pigeon.relay.dropped")
    defer { UserDefaults.standard.set(saved, forKey: "pigeon.relay.dropped") }
    var dropped = DroppedRelays()
    dropped.moved()
    RelaySettings.droppedRelays = dropped

    fixture.manager.announceRelayMove()

    let sent = try core.stateSnapshot().pendingOutbound
    XCTAssertEqual(sent.count, pending + 1)
    let delivered = try peer.receive(Array(sent.suffix(1)), label: "move")
    XCTAssertTrue(delivered.isEmpty || delivered.allSatisfy { $0.kind == .pairwise })
    let events = try peer.client.stateSnapshot().pendingEvents
    let update = events.compactMap { event -> PigeonDirectApplication.Body? in
      guard case .directApplicationReceived(let received) = event.body else { return nil }
      return received.application.body
    }
    guard case .contactCardUpdate(let card, _) = update.last else {
      return XCTFail("the peer did not receive a card update: \(update)")
    }
    XCTAssertEqual(try PigeonContactCard(decoding: card).memberID, fixture.manager.myMemberID)
    XCTAssertNil(RelaySettings.droppedRelays.pendingMove)
  }

  func testADroppedRelayIsLetGoOnceEveryContactAcknowledgesTheMove() throws {
    let keys = ["pigeon.relay.urls", "pigeon.relay.disabled", "pigeon.relay.dropped"]
    let saved = keys.map { UserDefaults.standard.object(forKey: $0) }
    defer { for (key, value) in zip(keys, saved) { UserDefaults.standard.set(value, forKey: key) } }
    UserDefaults.standard.removeObject(forKey: "pigeon.relay.dropped")
    let old = try XCTUnwrap(URL(string: "wss://old.relay.example/ws"))
    let new = try XCTUnwrap(URL(string: "wss://new.relay.example/ws"))
    RelaySettings.setEntries([
      RelayEntry(url: old, enabled: true),
      RelayEntry(url: RelaySettings.recommendedURL, enabled: false),
    ])
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    let peer = try makeCorePeer(seedByte: 75)
    let contact = try fixture.manager.establishChat(with: peer)
    _ = try peer.client.execute(
      PigeonCoreCommand(
        id: "peer-accepts",
        body: .setPairwiseRelationship(
          PigeonSetPairwiseRelationship(
            memberID: try XCTUnwrap(fixture.manager.myMemberID), relationship: .contact))))
    let core = try XCTUnwrap(fixture.manager.coreClient)
    let pending = try core.stateSnapshot().pendingOutbound.count

    fixture.manager.setRelayEntries([
      RelayEntry(url: new, enabled: true),
      RelayEntry(url: RelaySettings.recommendedURL, enabled: false),
    ])

    XCTAssertEqual(fixture.manager.drainingRelayURLs, [old])
    XCTAssertFalse(fixture.manager.relayDrained(old), "the contact may still deposit there")
    let sent = try core.stateSnapshot().pendingOutbound
    XCTAssertEqual(sent.count, pending + 1, "the move goes to the contact")
    try peer.receive(Array(sent.suffix(1)), label: "move")
    let updateID = try XCTUnwrap(
      peer.client.stateSnapshot().pendingEvents.compactMap { event -> String? in
        guard case .directApplicationReceived(let received) = event.body,
          case .contactCardUpdate = received.application.body
        else { return nil }
        return received.application.id
      }.last)

    try fixture.manager.absorbCoreEvents([
      PigeonCoreEvent(
        id: "move-receipt",
        body: .directApplicationReceived(
          PigeonDirectApplicationReceivedEvent(
            senderIdentity: peer.identity.rootPublicKey, senderMemberID: contact.id,
            application: PigeonDirectApplication(
              id: UUID().uuidString, body: .acknowledgement(messageID: updateID)))))
    ])

    XCTAssertTrue(fixture.manager.relayDrained(old))
    XCTAssertEqual(fixture.manager.drainingRelayURLs, [])
  }
}
