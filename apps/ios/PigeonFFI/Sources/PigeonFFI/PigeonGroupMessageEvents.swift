import Foundation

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

/// Another member's edit. Apply it only if `pigeonCheckMessageChange` allows
/// `senderIdentity` to edit the original.
public struct PigeonGroupMessageEditedEvent: Equatable, Sendable {
  public let groupID: Data
  public let messageID: String
  public let senderIdentity: Data
  public let targetMessageID: String
  public let body: Data
  public let epoch: UInt64

  public init(
    groupID: Data, messageID: String, senderIdentity: Data, targetMessageID: String,
    body: Data, epoch: UInt64
  ) {
    self.groupID = groupID
    self.messageID = messageID
    self.senderIdentity = senderIdentity
    self.targetMessageID = targetMessageID
    self.body = body
    self.epoch = epoch
  }
}

/// Another member's delete for everyone. Apply it only if
/// `pigeonCheckMessageChange` allows `senderIdentity` to delete the original.
public struct PigeonGroupMessageDeletedEvent: Equatable, Sendable {
  public let groupID: Data
  public let messageID: String
  public let senderIdentity: Data
  public let targetMessageID: String
  public let epoch: UInt64

  public init(
    groupID: Data, messageID: String, senderIdentity: Data, targetMessageID: String,
    epoch: UInt64
  ) {
    self.groupID = groupID
    self.messageID = messageID
    self.senderIdentity = senderIdentity
    self.targetMessageID = targetMessageID
    self.epoch = epoch
  }
}

/// A member displayed `messageIDs`, all sent by this device.
public struct PigeonGroupMessagesReadEvent: Equatable, Sendable {
  public let groupID: Data
  public let readerIdentity: Data
  public let messageIDs: [String]
  public let epoch: UInt64

  public init(groupID: Data, readerIdentity: Data, messageIDs: [String], epoch: UInt64) {
    self.groupID = groupID
    self.readerIdentity = readerIdentity
    self.messageIDs = messageIDs
    self.epoch = epoch
  }
}

/// A member started or stopped typing. Never history and never a notification.
public struct PigeonGroupTypingChangedEvent: Equatable, Sendable {
  public let groupID: Data
  public let senderIdentity: Data
  public let typing: Bool

  public init(groupID: Data, senderIdentity: Data, typing: Bool) {
    self.groupID = groupID
    self.senderIdentity = senderIdentity
    self.typing = typing
  }
}
