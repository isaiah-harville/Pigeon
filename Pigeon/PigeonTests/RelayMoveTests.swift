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
  }
}
