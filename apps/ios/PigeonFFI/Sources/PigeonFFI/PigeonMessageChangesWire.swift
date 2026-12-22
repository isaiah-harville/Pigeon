import Foundation

extension PigeonCoreOutboundDelivery {
  init(proto: Pigeon_Wire_V1_OutboundDelivery) {
    switch proto {
    case .unspecified: self = .unspecified
    case .quiet: self = .quiet
    case .live: self = .live
    case .UNRECOGNIZED(let raw): self = .unknown(raw)
    }
  }
}

extension PigeonCoreCommand {
  func encodeGroupChangeBody(into command: inout Pigeon_Wire_V1_ClientCommand) -> Bool {
    switch body {
    case .sendGroupEdit(let value):
      var edit = Pigeon_Wire_V1_SendGroupEdit()
      edit.groupID = value.groupID
      edit.targetMessageID = value.targetMessageID
      edit.body = value.body
      edit.senderTimestampMs = value.senderTimestampMilliseconds
      command.sendGroupEdit = edit
    case .sendGroupDeletion(let value):
      var deletion = Pigeon_Wire_V1_SendGroupDeletion()
      deletion.groupID = value.groupID
      deletion.targetMessageID = value.targetMessageID
      deletion.senderTimestampMs = value.senderTimestampMilliseconds
      command.sendGroupDeletion = deletion
    case .sendGroupReadReceipts(let value):
      var receipts = Pigeon_Wire_V1_SendGroupReadReceipts()
      receipts.groupID = value.groupID
      receipts.messages = value.messages.map { message in
        var read = Pigeon_Wire_V1_GroupReadMessage()
        read.originalSenderIdentity = message.originalSenderIdentity
        read.messageID = message.messageID
        return read
      }
      command.sendGroupReadReceipts = receipts
    case .sendGroupTyping(let groupID, let typing):
      var body = Pigeon_Wire_V1_SendGroupTyping()
      body.groupID = groupID
      body.typing = typing
      command.sendGroupTyping = body
    default:
      return false
    }
    return true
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
