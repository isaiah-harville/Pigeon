import Foundation

extension PigeonCoreCommand {
  func proto() throws -> Pigeon_Wire_V1_ClientCommand {
    var command = Pigeon_Wire_V1_ClientCommand()
    command.version = pigeonCoreProtocolVersion
    command.commandID = id
    if try encodeInviteBody(into: &command) || encodeGroupBody(into: &command)
      || encodeGroupChangeBody(into: &command)
    {
      return command
    }
    guard try encodePairwiseBody(into: &command) else {
      throw PigeonCoreWireError.invalidCommandBody
    }
    return command
  }

  private func encodeGroupBody(into command: inout Pigeon_Wire_V1_ClientCommand) throws -> Bool {
    switch body {
    case .createGroup(let value):
      command.createGroup = value.proto()
    case .sendGroupMessage(let value):
      command.sendGroupMessage = value.proto()
    case .sendGroupReaction(let value):
      command.sendGroupReaction = value.proto()
    case .applyInbound(let value):
      command.applyInbound = try value.proto()
    case .changeGroupPolicy(let value):
      command.changeGroupPolicy = try value.proto()
    case .acknowledgeEffects(let value):
      command.acknowledgeEffects = value.proto()
    case .confirmGroupRelayAuthorization(let value):
      var confirmation = Pigeon_Wire_V1_ConfirmGroupRelayAuthorization()
      confirmation.groupID = value.groupID
      confirmation.capabilityID = value.capabilityID
      command.confirmGroupRelayAuthorization = confirmation
    case .recoverGroup(let value):
      var recovery = Pigeon_Wire_V1_RecoverGroup()
      recovery.recoveryCertificate = value.recoveryCertificate
      command.recoverGroup = recovery
    case .beginGroupRecovery(let value):
      var recovery = Pigeon_Wire_V1_BeginGroupRecovery()
      recovery.groupID = value.groupID
      recovery.replacementRelayURL = value.replacementRelayURL
      recovery.replacementCoordinationID = value.replacementCoordinationID
      recovery.replacementCoordinatorPublicKey = value.replacementCoordinatorPublicKey
      command.beginGroupRecovery = recovery
    case .flushGroupAcknowledgements(let groupID):
      var flush = Pigeon_Wire_V1_FlushGroupAcknowledgements()
      flush.groupID = groupID ?? Data()
      command.flushGroupAcknowledgements = flush
    default:
      return false
    }
    return true
  }

  private func encodeInviteBody(into command: inout Pigeon_Wire_V1_ClientCommand) -> Bool {
    switch body {
    case .createGroupInvite(let value): command.createGroupInvite = value.proto()
    case .revokeGroupInvite(let value): command.revokeGroupInvite = value.proto()
    case .startGroupInviteJoin(let value): command.startGroupInviteJoin = value.proto()
    case .applyGroupInviteInboxEnvelope(let value):
      command.applyGroupInviteInboxEnvelope = value.proto()
    case .decideGroupInviteRequest(let value): command.decideGroupInviteRequest = value.proto()
    case .applyGroupInviteReply(let value): command.applyGroupInviteReply = value.proto()
    case .refreshGroupInvites(let value): command.refreshGroupInvites = value.proto()
    default: return false
    }
    return true
  }

  private func encodePairwiseBody(into command: inout Pigeon_Wire_V1_ClientCommand) throws -> Bool {
    switch body {
    case .registerPairwiseContact(let value):
      command.registerPairwiseContact = try value.proto()
    case .sendPairwiseControl(let value):
      command.sendPairwiseControl = try value.proto()
    case .sendDirectApplication(let value):
      command.sendDirectApplication = try value.proto()
    case .setPairwiseRelationship(let value):
      command.setPairwiseRelationship = try value.proto()
    case .removePairwiseContact(let memberID):
      var body = Pigeon_Wire_V1_RemovePairwiseContact()
      body.memberID = memberID
      command.removePairwiseContact = body
    case .blockPairwiseContact(let memberID):
      var body = Pigeon_Wire_V1_RemovePairwiseContact()
      body.memberID = memberID
      body.block = true
      command.removePairwiseContact = body
    case .unblockPairwiseContact(let memberID):
      var body = Pigeon_Wire_V1_UnblockPairwiseContact()
      body.memberID = memberID
      command.unblockPairwiseContact = body
    default:
      return false
    }
    return true
  }
}

extension PigeonSendGroupMessage {
  func proto() -> Pigeon_Wire_V1_SendGroupMessage {
    var body = Pigeon_Wire_V1_SendGroupMessage()
    body.groupID = groupID
    body.messageID = messageID
    body.body = self.body
    body.replyToMessageID = replyToMessageID ?? ""
    body.senderTimestampMs = senderTimestampMilliseconds
    if let linkPreview { body.linkPreview = linkPreview.proto }
    body.attachments = attachments.map(\.proto)
    return body
  }
}

extension PigeonApplyInbound {
  func proto() throws -> Pigeon_Wire_V1_ApplyInbound {
    var body = Pigeon_Wire_V1_ApplyInbound()
    body.kind = try kind.proto()
    body.payload = payload
    body.requestID = requestID
    body.nowMs = nowMilliseconds
    return body
  }
}

extension PigeonChangeGroupPolicy {
  func proto() throws -> Pigeon_Wire_V1_ChangeGroupPolicy {
    var body = Pigeon_Wire_V1_ChangeGroupPolicy()
    body.groupID = groupID
    body.kind = try kind.proto()
    body.subjectIdentity = subjectIdentity
    body.stringValue = stringValue
    body.boolValue = boolValue
    return body
  }
}
