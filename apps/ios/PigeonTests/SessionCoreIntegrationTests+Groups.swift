import CryptoKit
import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

extension SessionCoreIntegrationTests {
  func testCreateGroupResolvesCoordinatorKeyAndStagesPairwiseInvitations() async throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    let relay = try XCTUnwrap(URL(string: "wss://relay.example/ws"))
    let peers = try [33, 34].map { seed -> Contact in
      try fixture.manager.establishChat(with: try makeCorePeer(seedByte: UInt8(seed)))
    }
    let coordinatorKey = try MLDSA65.PrivateKey().publicKey.rawRepresentation
    fixture.manager.resolveGroupCoordinatorKey = { requestedRelay in
      XCTAssertEqual(requestedRelay, relay)
      return coordinatorKey
    }

    let output = try await fixture.manager.createGroup(
      name: "Bird Friends", memberIDs: Set(peers.map(\.id)), relayURL: relay)

    XCTAssertEqual(output.outbound.count, 2)
    XCTAssertTrue(output.outbound.allSatisfy { $0.kind == .pairwise })
    XCTAssertEqual(Set(output.outbound.map(\.relayURL)), [relay.absoluteString])
  }

  func testCreateGroupRejectsContactsWithoutAnEstablishedChat() async throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    let relay = try XCTUnwrap(URL(string: "wss://relay.example/ws"))
    let peers = try [35, 36].map { seed -> Contact in
      let peer = try makeCorePeer(seedByte: UInt8(seed))
      return Contact(
        card: peer.card.card, displayName: "Peer \(seed)", relayURLs: [relay],
        verifiedInPerson: true)
    }
    fixture.manager.contacts = peers
    fixture.manager.resolveGroupCoordinatorKey = { _ in
      XCTFail("invalid draft must not contact the relay")
      return Data()
    }

    do {
      _ = try await fixture.manager.createGroup(
        name: "Bird Friends", memberIDs: Set(peers.map(\.id)), relayURL: relay)
      XCTFail("Expected unreachable member error")
    } catch {
      XCTAssertEqual(error as? SessionManager.GroupCreationError, .unreachableMember)
    }
  }

  func testRecoverGroupRejectsNonAdminBeforeResolvingReplacementRelay() async throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    let relay = try XCTUnwrap(URL(string: "wss://replacement.example/group/ws"))
    let group = PigeonGroupState(
      groupID: Data(repeating: 1, count: 32),
      ownerIdentity: Data(repeating: 2, count: 32),
      adminIdentities: [Data(repeating: 2, count: 32)],
      memberIdentities: [
        Data(repeating: 2, count: 32), fixture.manager.myID, Data(repeating: 4, count: 32),
      ],
      name: "Birds", relayURL: "https://relay.example",
      coordinationID: Data(repeating: 5, count: 32),
      epoch: 3, policyRevision: 1, dissolved: false,
      capabilityPublicKey: Data(repeating: 6, count: 32),
      capabilityID: Data(repeating: 8, count: 32),
      coordinatorPublicKey: Data(repeating: 7, count: 32))
    fixture.manager.resolveGroupCoordinatorKey = { _ in
      XCTFail("unauthorized recovery must not contact the replacement relay")
      return Data()
    }

    do {
      _ = try await fixture.manager.recoverGroup(
        ChatGroup(group), using: relay)
      XCTFail("Expected unauthorized recovery error")
    } catch {
      XCTAssertEqual(error as? SessionManager.GroupRecoveryError, .unauthorized)
    }
  }

  func testOwnerRelayChangeRejectsDifferentCoordinatorBeforeCallingCore() async throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    let relay = try XCTUnwrap(URL(string: "wss://replacement.example/group/ws"))
    let group = PigeonGroupState(
      groupID: Data(repeating: 1, count: 32),
      ownerIdentity: fixture.manager.myID,
      adminIdentities: [fixture.manager.myID],
      memberIdentities: [
        fixture.manager.myID, Data(repeating: 3, count: 32), Data(repeating: 4, count: 32),
      ],
      name: "Birds", relayURL: "https://relay.example",
      coordinationID: Data(repeating: 5, count: 32),
      epoch: 3, policyRevision: 1, dissolved: false,
      capabilityPublicKey: Data(repeating: 6, count: 32),
      capabilityID: Data(repeating: 8, count: 32),
      coordinatorPublicKey: Data(repeating: 7, count: 32))
    fixture.manager.coreGroups = [group]
    fixture.manager.resolveGroupCoordinatorKey = { _ in Data(repeating: 9, count: 32) }

    do {
      _ = try await fixture.manager.changeGroupRelay(ChatGroup(group), to: relay)
      XCTFail("Expected coordinator mismatch")
    } catch {
      XCTAssertEqual(error as? SessionManager.GroupRecoveryError, .coordinatorMismatch)
    }
  }

  func testGroupSendRejectsWhitespaceBeforeCallingCore() throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }

    XCTAssertThrowsError(
      try fixture.manager.sendGroupMessage(
        "   \n", in: ChatGroup(groupState(name: "Birds", revision: 1)), replyToMessageID: nil,
        linkPreview: nil
      )
    ) { error in
      XCTAssertEqual(error as? SessionManager.GroupMessagingError, .invalidMessage)
    }
  }

  func testGroupSendRejectsInactiveMembershipBeforeCallingCore() throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }

    XCTAssertThrowsError(
      try fixture.manager.sendGroupMessage(
        "hello", in: ChatGroup(groupState(name: "Birds", revision: 1)), replyToMessageID: nil,
        linkPreview: nil
      )
    ) { error in
      XCTAssertEqual(error as? SessionManager.GroupMessagingError, .inactiveGroup)
    }
  }

  func testAddingContactOpensAChatThatCarriesGroupControls() throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    let peer = try makeCorePeer(seedByte: 32)
    let relay = try XCTUnwrap(URL(string: "wss://relay.example/ws"))

    try fixture.manager.establishChat(with: peer, admission: .outgoingRequest)
    let output = try fixture.manager.executeCore(
      PigeonCoreCommand(
        id: "send-registered-control",
        body: .sendPairwiseControl(
          PigeonSendPairwiseControl(
            recipientIdentity: peer.identity.rootPublicKey,
            contentKind: .groupWelcome,
            payload: Data("opaque welcome".utf8)))))

    XCTAssertEqual(output.outbound.map(\.kind), [.pairwise])
    XCTAssertEqual(output.outbound.first?.relayURL, relay.absoluteString)
  }
}
