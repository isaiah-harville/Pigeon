import Foundation

public struct PigeonCoreCommand: Equatable, Sendable {
  public enum Body: Equatable, Sendable {
    case createGroup(PigeonCreateGroup)
    case sendGroupMessage(PigeonSendGroupMessage)
    case applyInbound(PigeonApplyInbound)
    case changeGroupPolicy(PigeonChangeGroupPolicy)
    case acknowledgeEffects(PigeonAcknowledgeEffects)
    case confirmGroupRelayAuthorization(PigeonConfirmGroupRelayAuthorization)
    case recoverGroup(PigeonRecoverGroup)
    case beginGroupRecovery(PigeonBeginGroupRecovery)
    /// Sends queued group delivery receipts for one group, or every group when nil.
    case flushGroupAcknowledgements(groupID: Data?)
    case createGroupInvite(PigeonCreateGroupInvite)
    case revokeGroupInvite(PigeonRevokeGroupInvite)
    case startGroupInviteJoin(PigeonStartGroupInviteJoin)
    case applyGroupInviteInboxEnvelope(PigeonApplyGroupInviteInboxEnvelope)
    case decideGroupInviteRequest(PigeonDecideGroupInviteRequest)
    case applyGroupInviteReply(PigeonApplyGroupInviteReply)
    case refreshGroupInvites(PigeonRefreshGroupInvites)
    case ensurePairwiseAccount
    case registerPairwiseContact(PigeonRegisterPairwiseContact)
    case sendPairwiseControl(PigeonSendPairwiseControl)
    case sendDirectApplication(PigeonSendDirectApplication)
    case setPairwiseRelationship(PigeonSetPairwiseRelationship)
    case removePairwiseContact(identity: Data)
    case migrateLegacyPairwiseState(PigeonLegacyPairwiseMigration)
  }

  public let id: String
  public let body: Body

  public init(id: String, body: Body) {
    self.id = id
    self.body = body
  }
}

public struct PigeonCreateGroup: Equatable, Sendable {
  public let name: String
  public let memberIdentities: [Data]
  public let relayURL: String
  public let meshEnabled: Bool
  public let coordinatorPublicKey: Data

  public init(
    name: String,
    memberIdentities: [Data],
    relayURL: String,
    meshEnabled: Bool,
    coordinatorPublicKey: Data
  ) {
    self.name = name
    self.memberIdentities = memberIdentities
    self.relayURL = relayURL
    self.meshEnabled = meshEnabled
    self.coordinatorPublicKey = coordinatorPublicKey
  }
}

public struct PigeonSendGroupMessage: Equatable, Sendable {
  public let groupID: Data
  public let messageID: String
  public let body: Data
  public let replyToMessageID: String?
  public let senderTimestampMilliseconds: Int64

  public init(
    groupID: Data,
    messageID: String,
    body: Data,
    senderTimestampMilliseconds: Int64,
    replyToMessageID: String? = nil
  ) {
    self.groupID = groupID
    self.messageID = messageID
    self.body = body
    self.replyToMessageID = replyToMessageID
    self.senderTimestampMilliseconds = senderTimestampMilliseconds
  }
}

public struct PigeonApplyInbound: Equatable, Sendable {
  public let kind: PigeonCoreOutboundKind
  public let payload: Data
  public let requestID: String
  public let nowMilliseconds: Int64

  public init(
    kind: PigeonCoreOutboundKind, payload: Data, requestID: String,
    nowMilliseconds: Int64 = 0
  ) {
    self.kind = kind
    self.payload = payload
    self.requestID = requestID
    self.nowMilliseconds = nowMilliseconds
  }
}

public struct PigeonChangeGroupPolicy: Equatable, Sendable {
  public let groupID: Data
  public let kind: PigeonGroupPolicyChangeKind
  public let subjectIdentity: Data
  public let stringValue: String
  public let boolValue: Bool

  public init(
    groupID: Data,
    kind: PigeonGroupPolicyChangeKind,
    subjectIdentity: Data = Data(),
    stringValue: String = "",
    boolValue: Bool = false
  ) {
    self.groupID = groupID
    self.kind = kind
    self.subjectIdentity = subjectIdentity
    self.stringValue = stringValue
    self.boolValue = boolValue
  }
}

public enum PigeonCoreOutboundKind: Equatable, Sendable {
  case unspecified
  case pairwise
  case groupMessage
  case groupCoordinator
  case groupJoinRequest
  case mesh
  case groupJoinMaterial
  case groupWelcome
  case groupRelayRegistration
  case groupRelayControl
  case groupLeaveProposal
  case groupInviteRequest
  case groupInviteReply
  case groupInviteMaterial
  case unknown(Int)
}

public enum PigeonGroupPolicyChangeKind: Equatable, Sendable {
  case unspecified
  case memberAdded
  case memberRemoved
  case memberLeft
  case adminPromoted
  case adminDemoted
  case nameChanged
  case meshChanged
  case relayChanged
  case dissolved
  case unknown(Int)
}

public enum PigeonGroupDeliveryState: Equatable, Sendable {
  case unspecified
  case sending
  case sent
  case deliveredTo
  case delivered
  case failed
  case expired
  case unknown(Int)
}

/// Durable, read-only application projection rebuilt from the core checkpoint.
public struct PigeonCoreSnapshot: Equatable, Sendable {
  public let checkpointGeneration: UInt64
  public let groups: [PigeonGroupState]
  public let pendingOutbound: [PigeonCoreOutboundItem]
  public let pendingEvents: [PigeonCoreEvent]
  /// Verified public bundle for async pairwise establishment. Empty until the
  /// matching core-owned account has been durably initialized.
  public let pairwisePrekeyBundle: Data
  public let pairwiseContacts: [PigeonPairwiseContactState]
  public let groupInvites: [PigeonGroupInviteState]
  public let groupInviteJoins: [PigeonGroupInviteJoinState]

  public init(
    checkpointGeneration: UInt64,
    groups: [PigeonGroupState],
    pendingOutbound: [PigeonCoreOutboundItem] = [],
    pendingEvents: [PigeonCoreEvent] = [],
    pairwisePrekeyBundle: Data = Data(),
    pairwiseContacts: [PigeonPairwiseContactState] = [],
    groupInvites: [PigeonGroupInviteState] = [],
    groupInviteJoins: [PigeonGroupInviteJoinState] = []
  ) {
    self.checkpointGeneration = checkpointGeneration
    self.groups = groups
    self.pendingOutbound = pendingOutbound
    self.pendingEvents = pendingEvents
    self.pairwisePrekeyBundle = pairwisePrekeyBundle
    self.pairwiseContacts = pairwiseContacts
    self.groupInvites = groupInvites
    self.groupInviteJoins = groupInviteJoins
  }
}

public struct PigeonCoreOutboundItem: Equatable, Sendable {
  public let id: String
  public let kind: PigeonCoreOutboundKind
  public let relayURL: String
  public let destination: Data
  public let payload: Data
  public let localOnly: Bool

  public init(
    id: String, kind: PigeonCoreOutboundKind, relayURL: String,
    destination: Data, payload: Data, localOnly: Bool = false
  ) {
    self.id = id
    self.kind = kind
    self.relayURL = relayURL
    self.destination = destination
    self.payload = payload
    self.localOnly = localOnly
  }
}

public struct PigeonCoreEvent: Equatable, Sendable {
  public enum Body: Equatable, Sendable {
    case groupCreated(PigeonGroupCreatedEvent)
    case groupMessageReceived(PigeonGroupMessageReceivedEvent)
    case groupReactionReceived(PigeonGroupReactionReceivedEvent)
    case groupPolicyChanged(PigeonGroupPolicyChangedEvent)
    case groupDeliveryChanged(PigeonGroupDeliveryChangedEvent)
    case groupSecurityWarning(PigeonGroupSecurityWarningEvent)
    case groupInviteeNotAdded(PigeonGroupInviteeNotAddedEvent)
    case directApplicationReceived(PigeonDirectApplicationReceivedEvent)
  }

  public let id: String
  public let body: Body

  public init(id: String, body: Body) {
    self.id = id
    self.body = body
  }
}

public struct PigeonGroupCreatedEvent: Equatable, Sendable {
  public let groupID: Data
  public let ownerIdentity: Data
  public let name: String
  public let relayURL: String
  public let meshEnabled: Bool
  public let epoch: UInt64
  public let policyRevision: UInt64

  public init(
    groupID: Data, ownerIdentity: Data, name: String, relayURL: String,
    meshEnabled: Bool, epoch: UInt64, policyRevision: UInt64
  ) {
    self.groupID = groupID
    self.ownerIdentity = ownerIdentity
    self.name = name
    self.relayURL = relayURL
    self.meshEnabled = meshEnabled
    self.epoch = epoch
    self.policyRevision = policyRevision
  }

}

public struct PigeonGroupMessageReceivedEvent: Equatable, Sendable {
  public let groupID: Data
  public let messageID: String
  public let senderIdentity: Data
  public let body: Data
  public let replyToMessageID: String?
  public let epoch: UInt64

  public init(
    groupID: Data, messageID: String, senderIdentity: Data, body: Data,
    replyToMessageID: String?, epoch: UInt64
  ) {
    self.groupID = groupID
    self.messageID = messageID
    self.senderIdentity = senderIdentity
    self.body = body
    self.replyToMessageID = replyToMessageID
    self.epoch = epoch
  }

}

public struct PigeonGroupReactionReceivedEvent: Equatable, Sendable {
  public let groupID: Data
  public let messageID: String
  public let senderIdentity: Data
  public let targetMessageID: String
  public let reaction: String
  public let epoch: UInt64

  public init(
    groupID: Data, messageID: String, senderIdentity: Data, targetMessageID: String,
    reaction: String, epoch: UInt64
  ) {
    self.groupID = groupID
    self.messageID = messageID
    self.senderIdentity = senderIdentity
    self.targetMessageID = targetMessageID
    self.reaction = reaction
    self.epoch = epoch
  }

}

public struct PigeonGroupPolicyChangedEvent: Equatable, Sendable {
  public let kind: PigeonGroupPolicyChangeKind
  public let groupID: Data
  public let actorIdentity: Data
  public let subjectIdentity: Data
  public let epoch: UInt64
  public let policyRevision: UInt64
  public let name: String
  public let meshEnabled: Bool
  public let relayURL: String

  public init(
    kind: PigeonGroupPolicyChangeKind, groupID: Data, actorIdentity: Data,
    subjectIdentity: Data, epoch: UInt64, policyRevision: UInt64, name: String,
    meshEnabled: Bool, relayURL: String
  ) {
    self.kind = kind
    self.groupID = groupID
    self.actorIdentity = actorIdentity
    self.subjectIdentity = subjectIdentity
    self.epoch = epoch
    self.policyRevision = policyRevision
    self.name = name
    self.meshEnabled = meshEnabled
    self.relayURL = relayURL
  }

}

public struct PigeonGroupDeliveryChangedEvent: Equatable, Sendable {
  public let groupID: Data
  public let messageID: String
  public let state: PigeonGroupDeliveryState
  public let epoch: UInt64
  public let deliveredCount: UInt32
  public let intendedCount: UInt32

  public init(
    groupID: Data, messageID: String, state: PigeonGroupDeliveryState, epoch: UInt64,
    deliveredCount: UInt32, intendedCount: UInt32
  ) {
    self.groupID = groupID
    self.messageID = messageID
    self.state = state
    self.epoch = epoch
    self.deliveredCount = deliveredCount
    self.intendedCount = intendedCount
  }

}

/// The creator's core dropped an invitee it could not add after creating a
/// large group. `reason` is a short description for display.
public struct PigeonGroupInviteeNotAddedEvent: Equatable, Sendable {
  public let groupID: Data
  public let inviteeIdentity: Data
  public let reason: String
  public let epoch: UInt64

  public init(groupID: Data, inviteeIdentity: Data, reason: String, epoch: UInt64) {
    self.groupID = groupID
    self.inviteeIdentity = inviteeIdentity
    self.reason = reason
    self.epoch = epoch
  }
}

public struct PigeonGroupSecurityWarningEvent: Equatable, Sendable {
  public let groupID: Data
  public let code: UInt32
  public let evidenceID: Data
  public let epoch: UInt64

  public init(groupID: Data, code: UInt32, evidenceID: Data, epoch: UInt64) {
    self.groupID = groupID
    self.code = code
    self.evidenceID = evidenceID
    self.epoch = epoch
  }

}
