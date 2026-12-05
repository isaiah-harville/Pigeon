public enum PigeonGroupMessageOutcome: Equatable, Sendable {
  case unspecified
  case accepted
  case rejected
}

public struct PigeonCoreOutput: Equatable, Sendable {
  public let checkpointGeneration: UInt64
  public let events: [PigeonCoreEvent]
  public let outbound: [PigeonCoreOutboundItem]
  public let groupMessageOutcome: PigeonGroupMessageOutcome
  public let inviteEnvelopeOutcome: PigeonGroupInviteEnvelopeOutcome
}

extension PigeonCoreSnapshot {
  init(proto: Pigeon_Wire_V1_ClientSnapshot) throws {
    try self.init(
      checkpointGeneration: proto.checkpointGeneration,
      groups: proto.groups.map(PigeonGroupState.init(proto:)),
      pendingOutbound: proto.pendingOutbound.map(PigeonCoreOutboundItem.init(proto:)),
      pendingEvents: proto.pendingEvents.map(PigeonCoreEvent.init(proto:)),
      pairwiseContacts: proto.pairwiseContacts.map(PigeonPairwiseContactState.init(proto:)),
      groupInvites: proto.groupInvites.map(PigeonGroupInviteState.init(proto:)),
      groupInviteJoins: proto.groupInviteJoins.map(PigeonGroupInviteJoinState.init(proto:)))
  }
}

extension PigeonPairwiseContactState {
  init(proto: Pigeon_Wire_V1_PairwiseContactState) {
    self.init(
      identity: proto.identity,
      memberID: proto.memberID,
      relationship: PigeonPairwiseRelationship(proto: proto.relationship),
      introductionReceived: proto.introductionReceived,
      introductionSent: proto.introductionSent,
      established: proto.established,
      mailboxAddress: proto.mailboxAddress)
  }
}

extension PigeonGroupState {
  init(proto: Pigeon_Wire_V1_GroupState) {
    self.init(
      groupID: proto.groupID, ownerIdentity: proto.ownerIdentity,
      adminIdentities: proto.adminIdentities, memberIdentities: proto.memberIdentities,
      name: proto.name, relayURL: proto.relayURL, coordinationID: proto.coordinationID,
      meshEnabled: proto.meshEnabled, epoch: proto.epoch,
      policyRevision: proto.policyRevision, dissolved: proto.dissolved,
      capabilityPublicKey: proto.capabilityPublicKey,
      capabilityID: proto.capabilityID,
      coordinatorPublicKey: proto.coordinatorPublicKey,
      coordinatorSequence: proto.coordinatorSequence,
      localLeavePending: proto.localLeavePending,
      pendingInviteeIdentities: proto.pendingInviteeIdentities)
  }
}
