import Foundation

public struct PigeonCoreCommand: Equatable, Sendable {
  public enum Body: Equatable, Sendable {
    case createGroup(PigeonCreateGroup)
    case sendGroupMessage(PigeonSendGroupMessage)
    case sendGroupEdit(PigeonSendGroupEdit)
    case sendGroupDeletion(PigeonSendGroupDeletion)
    case sendGroupReadReceipts(PigeonSendGroupReadReceipts)
    /// Queues a live item; the host drops it if no live path is open.
    case sendGroupTyping(groupID: Data, typing: Bool)
    case sendGroupReaction(PigeonSendGroupReaction)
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
    case registerPairwiseContact(PigeonRegisterPairwiseContact)
    case sendPairwiseControl(PigeonSendPairwiseControl)
    case sendDirectApplication(PigeonSendDirectApplication)
    case setPairwiseRelationship(PigeonSetPairwiseRelationship)
    case removePairwiseContact(memberID: Data)
    case blockPairwiseContact(memberID: Data)
    case unblockPairwiseContact(memberID: Data)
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
  public let linkPreview: PigeonLinkPreview?
  public let attachments: [PigeonAttachmentPointer]

  public init(
    groupID: Data,
    messageID: String,
    body: Data,
    senderTimestampMilliseconds: Int64,
    replyToMessageID: String? = nil,
    linkPreview: PigeonLinkPreview? = nil,
    attachments: [PigeonAttachmentPointer] = []
  ) {
    self.groupID = groupID
    self.messageID = messageID
    self.body = body
    self.replyToMessageID = replyToMessageID
    self.senderTimestampMilliseconds = senderTimestampMilliseconds
    self.linkPreview = linkPreview
    self.attachments = attachments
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
  case groupJoinMaterial
  case groupWelcome
  case groupRelayRegistration
  case groupRelayControl
  case groupInviteRequest
  case groupInviteReply
  case groupInviteMaterial
  case groupWelcomeDrop
  case groupWelcomeFetch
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
  public let pairwiseContacts: [PigeonPairwiseContactState]
  public let groupInvites: [PigeonGroupInviteState]
  public let groupInviteJoins: [PigeonGroupInviteJoinState]

  public init(
    checkpointGeneration: UInt64,
    groups: [PigeonGroupState],
    pendingOutbound: [PigeonCoreOutboundItem] = [],
    pendingEvents: [PigeonCoreEvent] = [],
    pairwiseContacts: [PigeonPairwiseContactState] = [],
    groupInvites: [PigeonGroupInviteState] = [],
    groupInviteJoins: [PigeonGroupInviteJoinState] = []
  ) {
    self.checkpointGeneration = checkpointGeneration
    self.groups = groups
    self.pendingOutbound = pendingOutbound
    self.pendingEvents = pendingEvents
    self.pairwiseContacts = pairwiseContacts
    self.groupInvites = groupInvites
    self.groupInviteJoins = groupInviteJoins
  }
}

public struct PigeonCoreEvent: Equatable, Sendable {
  public enum Body: Equatable, Sendable {
    case groupCreated(PigeonGroupCreatedEvent)
    case groupMessageReceived(PigeonGroupMessageReceivedEvent)
    case groupReactionReceived(PigeonGroupReactionReceivedEvent)
    case groupMessageEdited(PigeonGroupMessageEditedEvent)
    case groupMessageDeleted(PigeonGroupMessageDeletedEvent)
    case groupMessagesRead(PigeonGroupMessagesReadEvent)
    case groupTypingChanged(PigeonGroupTypingChangedEvent)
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
  public let linkPreview: PigeonLinkPreview?
  public let attachments: [PigeonAttachmentPointer]

  public init(
    groupID: Data, messageID: String, senderIdentity: Data, body: Data,
    replyToMessageID: String?, epoch: UInt64, linkPreview: PigeonLinkPreview? = nil,
    attachments: [PigeonAttachmentPointer] = []
  ) {
    self.groupID = groupID
    self.messageID = messageID
    self.senderIdentity = senderIdentity
    self.body = body
    self.replyToMessageID = replyToMessageID
    self.epoch = epoch
    self.linkPreview = linkPreview
    self.attachments = attachments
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
