import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

extension SessionCoreIntegrationTests {
  func testPersistedDirectSystemEventStagesEndToEndAcknowledgement() throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    let peer = try makeCorePeer(seedByte: 62)
    let contact = try fixture.manager.establishChat(with: peer)
    let applicationID = "22222222-2222-2222-2222-222222222223"
    let event = PigeonCoreEvent(
      id: "direct-system-event",
      body: .directApplicationReceived(
        PigeonDirectApplicationReceivedEvent(
          senderIdentity: peer.identity.rootPublicKey,
          senderMemberID: contact.id,
          application: PigeonDirectApplication(
            id: applicationID,
            body: .screenshotNotice))))

    try fixture.manager.absorbCoreEvents([event])

    XCTAssertEqual(fixture.manager.conversationStore.messages(for: contact.id).count, 1)
    let snapshot = try XCTUnwrap(fixture.manager.coreClient?.stateSnapshot())
    XCTAssertTrue(snapshot.pendingEvents.isEmpty)
    XCTAssertEqual(snapshot.pendingOutbound.count, 1)
    XCTAssertEqual(snapshot.pendingOutbound.first?.kind, .pairwise)
  }

  func testDirectEventsThisAppCannotUseAreConsumed() throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    let peer = try makeCorePeer(seedByte: 63)
    let known = try fixture.manager.establishChat(with: peer)
    let stranger = try makeCorePeer(seedByte: 64)
    let notInCore = try makeCorePeer(seedByte: 65)
    fixture.manager.contacts.append(
      Contact(card: notInCore.card.card, displayName: "Gone", verifiedInPerson: true))
    let message = PigeonDirectApplication.Body.message(
      PigeonDirectMessage(text: "hello", senderTimestampMilliseconds: 1))
    let unusable: [(String, CorePeerFixture, PigeonDirectApplication.Body)] = [
      ("a sender with no contact and no card", stranger, message),
      ("an unknown transport mode", peer, .transportState(.unknown(9))),
      ("a sender the core no longer has", notInCore, message),
    ]

    for (index, (reason, sender, body)) in unusable.enumerated() {
      XCTAssertNoThrow(
        try fixture.manager.absorbCoreEvents([
          PigeonCoreEvent(
            id: "unusable-\(index)",
            body: .directApplicationReceived(
              PigeonDirectApplicationReceivedEvent(
                senderIdentity: sender.identity.rootPublicKey, senderMemberID: sender.memberID,
                application: PigeonDirectApplication(id: UUID().uuidString, body: body))))
        ]), reason)
    }

    XCTAssertFalse(fixture.manager.contacts.contains { $0.id == stranger.memberID })
    XCTAssertTrue(fixture.manager.isPersistenceHealthy)
    XCTAssertTrue(fixture.manager.conversationStore.messages(for: known.id).isEmpty)
  }

  func testAMessageSentAgainUnderTheSameIDDoesNotStayPending() throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    let peer = try makeCorePeer(seedByte: 66)
    let contact = try fixture.manager.establishChat(with: peer)
    _ = try peer.client.execute(
      PigeonCoreCommand(
        id: "peer-accepts",
        body: .setPairwiseRelationship(
          PigeonSetPairwiseRelationship(
            memberID: fixture.manager.memberID, relationship: .contact))))
    let applicationID = UUID().uuidString

    for attempt in 1...2 {
      let sent = try peer.client.execute(
        PigeonCoreCommand(
          id: "send-\(attempt)",
          body: .sendDirectApplication(
            PigeonSendDirectApplication(
              recipientMemberID: fixture.manager.memberID,
              application: PigeonDirectApplication(
                id: applicationID,
                body: .message(
                  PigeonDirectMessage(text: "hello", senderTimestampMilliseconds: 1))),
              localOnly: false, senderContactCard: Data()))))
      let item = try XCTUnwrap(sent.outbound.first { $0.kind == .pairwise })
      XCTAssertEqual(
        fixture.manager.consumePairwiseMessage(item.payload, requestID: "copy-\(attempt)"),
        .consumed)
      XCTAssertEqual(
        try fixture.manager.coreClient?.stateSnapshot().pendingEvents, [], "copy \(attempt)")
    }

    XCTAssertEqual(
      fixture.manager.conversationStore.messages(for: contact.id).map(\.text), ["hello"])
  }
}
