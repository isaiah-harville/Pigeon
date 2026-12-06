import Foundation
import PigeonFFI

@testable import Pigeon

enum GroupRelayFixture {
  static let coordinationID = Data(repeating: 3, count: 32)

  static func group() -> PigeonGroupState {
    PigeonGroupState(
      groupID: Data(repeating: 1, count: 32),
      ownerIdentity: Data(repeating: 2, count: 32),
      adminIdentities: [Data(repeating: 2, count: 32)],
      memberIdentities: [Data(repeating: 2, count: 32)],
      name: "Birds", relayURL: "wss://relay.example/group",
      coordinationID: coordinationID, meshEnabled: false,
      epoch: 9, policyRevision: 9, dissolved: false,
      capabilityPublicKey: Data(repeating: 4, count: 32),
      capabilityID: Data(repeating: 5, count: 32),
      coordinatorPublicKey: Data(repeating: 6, count: 32),
      coordinatorSequence: 0)
  }

  /// A group item carrying the corpus ciphertext.
  static func append(
    _ id: String, delivery: PigeonCoreOutboundDelivery = .unspecified
  ) -> GroupRelayEffect {
    GroupRelayEffect(
      id: id,
      action: .append(
        PigeonGroupRelayAppend(coordinationID: coordinationID, ciphertext: Data([1, 2, 3]))),
      delivery: delivery)
  }
}
