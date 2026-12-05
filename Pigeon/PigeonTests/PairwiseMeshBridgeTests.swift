import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

final class PairwiseMeshBridgeTests: XCTestCase {
  func testFanoutWrapsOnlyPairwiseEffectsForLocalContacts() {
    let sender = Data(repeating: 1, count: 32)
    let local = Data(repeating: 2, count: 32)
    let remote = Data(repeating: 3, count: 32)
    let localItem = item(id: "local", destination: local)
    let remoteItem = item(id: "remote", destination: remote, localOnly: false)
    let groupItem = PigeonCoreOutboundItem(
      id: "group", kind: .groupMessage, relayURL: "wss://relay.example",
      destination: local, payload: Data([9]))
    var sentItemIDs: Set<String> = []

    let envelopes = PairwiseMeshBridge.outboundEnvelopes(
      items: [localItem, remoteItem, groupItem], sender: sender,
      sentItemIDs: &sentItemIDs, opensChatLocally: { _ in true })

    XCTAssertEqual(envelopes.count, 1)
    XCTAssertEqual(envelopes[0].type, .pairwise)
    XCTAssertEqual(envelopes[0].sender, sender)
    XCTAssertEqual(envelopes[0].recipient, local)
    XCTAssertEqual(envelopes[0].payload, localItem.payload)
    XCTAssertEqual(sentItemIDs, ["local"])
  }

  func testReconciliationAllowsOnlyNewPendingEffects() {
    let recipient = Data(repeating: 2, count: 32)
    var sentItemIDs: Set<String> = ["old", "pending"]

    let envelopes = PairwiseMeshBridge.outboundEnvelopes(
      items: [item(id: "pending", destination: recipient)],
      sender: Data(repeating: 1, count: 32), sentItemIDs: &sentItemIDs,
      opensChatLocally: { _ in true })

    XCTAssertTrue(envelopes.isEmpty)
    XCTAssertEqual(sentItemIDs, ["pending"])
  }

  func testAKeyPackageGoesOverTheMeshOnlyToAMailboxReachedLocally() throws {
    let peer = try makeCorePeer(seedByte: 51)
    let alice = try makeCorePeer(seedByte: 52)
    let keyPackage = try XCTUnwrap(
      alice.client.execute(
        PigeonCoreCommand(
          id: "alice-adds-peer",
          body: .registerPairwiseContact(
            PigeonRegisterPairwiseContact(contactCard: peer.card.card.encoded, relayURL: "")))
      ).outbound.first)
    XCTAssertFalse(keyPackage.localOnly, "the core addresses a KeyPackage to the relay")
    XCTAssertTrue(routesAsChatOpener(keyPackage))
    var sentItemIDs: Set<String> = []

    let overRelay = PairwiseMeshBridge.outboundEnvelopes(
      items: [keyPackage], sender: Data(repeating: 1, count: 32), sentItemIDs: &sentItemIDs,
      opensChatLocally: { _ in false })
    let overMesh = PairwiseMeshBridge.outboundEnvelopes(
      items: [keyPackage], sender: Data(repeating: 1, count: 32), sentItemIDs: &sentItemIDs,
      opensChatLocally: { $0 == peer.card.mailboxAddress })

    XCTAssertTrue(overRelay.isEmpty)
    XCTAssertEqual(overMesh.map(\.recipient), [peer.card.mailboxAddress])
  }

  func testAChatOpenerWithAnUnusableRelayStillGoesOverTheMesh() throws {
    let peer = try makeCorePeer(seedByte: 53)
    let alice = try makeCorePeer(seedByte: 54)
    let keyPackage = try XCTUnwrap(
      alice.client.execute(
        PigeonCoreCommand(
          id: "alice-adds-peer",
          body: .registerPairwiseContact(
            PigeonRegisterPairwiseContact(
              contactCard: peer.card.card.encoded, relayURL: "https://relay.example/ws")))
      ).outbound.first)
    var sentItemIDs: Set<String> = []

    let envelopes = PairwiseMeshBridge.outboundEnvelopes(
      items: [keyPackage], sender: Data(repeating: 1, count: 32), sentItemIDs: &sentItemIDs,
      opensChatLocally: { _ in true })

    XCTAssertEqual(envelopes.map(\.recipient), [peer.card.mailboxAddress])
  }

  func testALocalOnlyItemWithoutAPayloadIsNotMeshed() {
    let empty = PigeonCoreOutboundItem(
      id: "empty", kind: .pairwise, relayURL: "", destination: Data(repeating: 2, count: 32),
      payload: Data(), localOnly: true)
    var sentItemIDs: Set<String> = []

    let envelopes = PairwiseMeshBridge.outboundEnvelopes(
      items: [empty], sender: Data(repeating: 1, count: 32), sentItemIDs: &sentItemIDs,
      opensChatLocally: { _ in true })

    XCTAssertTrue(envelopes.isEmpty)
  }

  private func item(
    id: String, destination: Data, localOnly: Bool = true
  ) -> PigeonCoreOutboundItem {
    PigeonCoreOutboundItem(
      id: id, kind: .pairwise, relayURL: "wss://relay.example",
      destination: destination, payload: Data([7, 8]), localOnly: localOnly)
  }
}
