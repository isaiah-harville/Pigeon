import Foundation

public enum PigeonCoreWireError: Error, Equatable, Sendable {
  case missingEventBody
}

extension PigeonCoreEvent {
  /// Nil for a 1:1 event.
  init?(proto: Pigeon_Wire_V1_AppEvent) throws {
    id = proto.eventID
    switch proto.body {
    case .groupCreated(let event):
      body = .groupCreated(PigeonGroupCreatedEvent(proto: event))
    case .groupMessageReceived(let event):
      body = .groupMessageReceived(PigeonGroupMessageReceivedEvent(proto: event))
    case .groupReactionReceived(let event):
      body = .groupReactionReceived(PigeonGroupReactionReceivedEvent(proto: event))
    case .groupPolicyChanged(let event):
      body = .groupPolicyChanged(PigeonGroupPolicyChangedEvent(proto: event))
    case .groupDeliveryChanged(let event):
      body = .groupDeliveryChanged(PigeonGroupDeliveryChangedEvent(proto: event))
    case .groupSecurityWarning(let event):
      body = .groupSecurityWarning(PigeonGroupSecurityWarningEvent(proto: event))
    case .groupInviteeNotAdded(let event):
      body = .groupInviteeNotAdded(PigeonGroupInviteeNotAddedEvent(proto: event))
    case .groupMessageEdited(let event):
      body = .groupMessageEdited(PigeonGroupMessageEditedEvent(proto: event))
    case .groupMessageDeleted(let event):
      body = .groupMessageDeleted(PigeonGroupMessageDeletedEvent(proto: event))
    case .groupMessagesRead(let event):
      body = .groupMessagesRead(PigeonGroupMessagesReadEvent(proto: event))
    case .groupTypingChanged(let event):
      body = .groupTypingChanged(PigeonGroupTypingChangedEvent(proto: event))
    case .directApplicationReceived, .personDevicesChanged, .deviceJoinedPerson,
      .directoryConflict, .deviceListWanted, .deviceMissedMessages, .deviceNoteReceived,
      .messagesMissed, .groupCommitHeld, .groupDeviceNotAdded:
      return nil
    case nil:
      throw PigeonCoreWireError.missingEventBody
    }
  }
}

extension PigeonGroupCreatedEvent {
  init(proto: Pigeon_Wire_V1_GroupCreated) {
    self.init(
      groupID: proto.groupID, ownerIdentity: proto.ownerIdentity, name: proto.name,
      relayURL: proto.relayURL, epoch: proto.epoch,
      policyRevision: proto.policyRevision)
  }
}

extension PigeonGroupMessageReceivedEvent {
  init(proto: Pigeon_Wire_V1_GroupMessageReceived) {
    self.init(
      groupID: proto.groupID, messageID: proto.messageID,
      senderIdentity: proto.senderIdentity, body: proto.body,
      replyToMessageID: proto.replyToMessageID.nilIfEmpty, epoch: proto.epoch,
      linkPreview: proto.hasLinkPreview ? PigeonLinkPreview(proto: proto.linkPreview) : nil,
      attachments: proto.attachments.map(PigeonAttachmentPointer.init(proto:)))
  }
}

extension PigeonGroupReactionReceivedEvent {
  init(proto: Pigeon_Wire_V1_GroupReactionReceived) {
    self.init(
      groupID: proto.groupID, messageID: proto.messageID,
      senderIdentity: proto.senderIdentity, targetMessageID: proto.targetMessageID,
      reaction: proto.reaction, epoch: proto.epoch)
  }
}

extension PigeonGroupMessageEditedEvent {
  init(proto: Pigeon_Wire_V1_GroupMessageEdited) {
    self.init(
      groupID: proto.groupID, messageID: proto.messageID, senderIdentity: proto.senderIdentity,
      targetMessageID: proto.targetMessageID, body: proto.body, epoch: proto.epoch)
  }
}

extension PigeonGroupMessageDeletedEvent {
  init(proto: Pigeon_Wire_V1_GroupMessageDeleted) {
    self.init(
      groupID: proto.groupID, messageID: proto.messageID, senderIdentity: proto.senderIdentity,
      targetMessageID: proto.targetMessageID, epoch: proto.epoch)
  }
}

extension PigeonGroupMessagesReadEvent {
  init(proto: Pigeon_Wire_V1_GroupMessagesRead) {
    self.init(
      groupID: proto.groupID, readerIdentity: proto.readerIdentity,
      messageIDs: proto.messageIds, epoch: proto.epoch)
  }
}

extension PigeonGroupTypingChangedEvent {
  init(proto: Pigeon_Wire_V1_GroupTypingChanged) {
    self.init(groupID: proto.groupID, senderIdentity: proto.senderIdentity, typing: proto.typing)
  }
}

extension PigeonGroupPolicyChangedEvent {
  init(proto: Pigeon_Wire_V1_GroupPolicyChanged) {
    self.init(
      kind: PigeonGroupPolicyChangeKind(proto: proto.kind), groupID: proto.groupID,
      actorIdentity: proto.actorIdentity, subjectIdentity: proto.subjectIdentity,
      epoch: proto.epoch, policyRevision: proto.policyRevision, name: proto.name,
      relayURL: proto.relayURL)
  }
}

extension PigeonGroupDeliveryChangedEvent {
  init(proto: Pigeon_Wire_V1_GroupDeliveryChanged) {
    self.init(
      groupID: proto.groupID, messageID: proto.messageID,
      state: PigeonGroupDeliveryState(proto: proto.state), epoch: proto.epoch,
      deliveredCount: proto.deliveredCount, intendedCount: proto.intendedCount)
  }
}

extension PigeonGroupSecurityWarningEvent {
  init(proto: Pigeon_Wire_V1_GroupSecurityWarning) {
    self.init(
      groupID: proto.groupID, code: proto.code,
      evidenceID: proto.evidenceID, epoch: proto.epoch)
  }
}

extension PigeonGroupInviteeNotAddedEvent {
  init(proto: Pigeon_Wire_V1_GroupInviteeNotAdded) {
    self.init(
      groupID: proto.groupID, inviteeIdentity: proto.inviteeIdentity,
      reason: proto.reason, epoch: proto.epoch)
  }
}

extension PigeonGroupPolicyChangeKind {
  init(proto: Pigeon_Wire_V1_GroupPolicyChangeKind) {
    switch proto {
    // An old group setting that no longer does anything.
    case .unspecified, .meshChanged, .devicesChanged, .deviceRejected:
      self = .unspecified
    case .memberAdded: self = .memberAdded
    case .memberRemoved: self = .memberRemoved
    case .memberLeft: self = .memberLeft
    case .adminPromoted: self = .adminPromoted
    case .adminDemoted: self = .adminDemoted
    case .nameChanged: self = .nameChanged
    case .relayChanged: self = .relayChanged
    case .dissolved: self = .dissolved
    case .UNRECOGNIZED(let raw): self = .unknown(raw)
    }
  }
}

extension PigeonGroupDeliveryState {
  init(proto: Pigeon_Wire_V1_GroupDeliveryState) {
    switch proto {
    case .unspecified: self = .unspecified
    case .sending: self = .sending
    case .sent: self = .sent
    case .deliveredTo: self = .deliveredTo
    case .delivered: self = .delivered
    case .failed: self = .failed
    case .expired: self = .expired
    case .UNRECOGNIZED(let raw): self = .unknown(raw)
    }
  }
}

extension String {
  var nilIfEmpty: String? { isEmpty ? nil : self }
}
