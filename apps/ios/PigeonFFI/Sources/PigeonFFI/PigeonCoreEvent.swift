import Foundation

/// A group event that the core of versions before 2.6 still holds.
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
  public let epoch: UInt64
  public let policyRevision: UInt64

  public init(
    groupID: Data, ownerIdentity: Data, name: String, relayURL: String,
    epoch: UInt64, policyRevision: UInt64
  ) {
    self.groupID = groupID
    self.ownerIdentity = ownerIdentity
    self.name = name
    self.relayURL = relayURL
    self.epoch = epoch
    self.policyRevision = policyRevision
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
  public let relayURL: String

  public init(
    kind: PigeonGroupPolicyChangeKind, groupID: Data, actorIdentity: Data,
    subjectIdentity: Data, epoch: UInt64, policyRevision: UInt64, name: String,
    relayURL: String
  ) {
    self.kind = kind
    self.groupID = groupID
    self.actorIdentity = actorIdentity
    self.subjectIdentity = subjectIdentity
    self.epoch = epoch
    self.policyRevision = policyRevision
    self.name = name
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

public enum PigeonGroupPolicyChangeKind: Equatable, Sendable {
  case unspecified
  case memberAdded
  case memberRemoved
  case memberLeft
  case adminPromoted
  case adminDemoted
  case nameChanged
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
