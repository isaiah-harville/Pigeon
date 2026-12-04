import CryptoKit
import PigeonFFI
import XCTest

@testable import Pigeon

@MainActor
final class PairwiseAdmissionProjectionTests: XCTestCase {
  func testCoreSnapshotReconcilesPairwiseRequestAdmission() throws {
    let identity = try IdentityManager(
      store: InMemoryKeyStore(seed: Data(repeating: 23, count: 32)),
      postQuantumStore: InMemoryKeyStore(seed: Data(repeating: 23, count: 32)))
    let manager = SessionManager(
      identity: identity,
      mesh: MeshService(transport: NoopTransport()))
    let peer = try makeCorePeer(seedByte: 24)
    manager.contacts = [
      Contact(card: peer.card.card, displayName: "Peer", verifiedInPerson: true)
    ]

    manager.applyCoreSnapshot(
      snapshot(
        generation: 1, memberID: peer.memberID,
        relationship: .outgoingRequest, introductionSent: true))

    XCTAssertEqual(manager.contacts[0].requestState, ContactRequestState.outgoing)
    XCTAssertTrue(manager.contacts[0].introductionSent)

    manager.applyCoreSnapshot(
      snapshot(
        generation: 2, memberID: peer.memberID,
        relationship: .contact, introductionSent: false))

    XCTAssertEqual(manager.contacts[0].requestState, ContactRequestState.none)
    XCTAssertFalse(manager.contacts[0].introductionSent)
  }

  private func snapshot(
    generation: UInt64, memberID: Data,
    relationship: PigeonPairwiseRelationship, introductionSent: Bool
  ) -> PigeonCoreSnapshot {
    PigeonCoreSnapshot(
      checkpointGeneration: generation,
      groups: [],
      pairwiseContacts: [
        PigeonPairwiseContactState(
          identity: Data(), memberID: memberID, relationship: relationship,
          introductionReceived: false, introductionSent: introductionSent, established: false)
      ])
  }
}
