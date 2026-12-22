import Foundation
import PigeonClientSDK

/// Replaces the text of a message this device sent. Check it first with
/// `pigeonCheckMessageChange`; every member checks it again.
public struct PigeonSendGroupEdit: Equatable, Sendable {
  public let groupID: Data
  public let targetMessageID: String
  /// Empty only when the original has an attachment.
  public let body: Data
  public let senderTimestampMilliseconds: Int64

  public init(
    groupID: Data, targetMessageID: String, body: Data, senderTimestampMilliseconds: Int64
  ) {
    self.groupID = groupID
    self.targetMessageID = targetMessageID
    self.body = body
    self.senderTimestampMilliseconds = senderTimestampMilliseconds
  }
}

public struct PigeonSendGroupDeletion: Equatable, Sendable {
  public let groupID: Data
  public let targetMessageID: String
  public let senderTimestampMilliseconds: Int64

  public init(groupID: Data, targetMessageID: String, senderTimestampMilliseconds: Int64) {
    self.groupID = groupID
    self.targetMessageID = targetMessageID
    self.senderTimestampMilliseconds = senderTimestampMilliseconds
  }
}

/// A message this device displayed, named by its sender's root key and its id.
public struct PigeonGroupReadMessage: Equatable, Sendable {
  public let originalSenderIdentity: Data
  public let messageID: String

  public init(originalSenderIdentity: Data, messageID: String) {
    self.originalSenderIdentity = originalSenderIdentity
    self.messageID = messageID
  }
}

/// One read receipt for 1 to 128 messages.
public struct PigeonSendGroupReadReceipts: Equatable, Sendable {
  public let groupID: Data
  public let messages: [PigeonGroupReadMessage]

  public init(groupID: Data, messages: [PigeonGroupReadMessage]) {
    self.groupID = groupID
    self.messages = messages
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

public enum PigeonMessageChange: Equatable, Sendable {
  case edit(emptyText: Bool)
  case delete
}

/// The message a change targets, as the host holds it. `sender` is a root key
/// in groups, and in 1:1 chats the same form the host passes as the changer.
public struct PigeonOriginalMessage: Equatable, Sendable {
  public let sender: Data
  /// This device's clock when it received the original, or sent it.
  public let receivedAtMilliseconds: UInt64
  public let deleted: Bool
  public let hasAttachments: Bool

  public init(
    sender: Data, receivedAtMilliseconds: UInt64, deleted: Bool = false,
    hasAttachments: Bool = false
  ) {
    self.sender = sender
    self.receivedAtMilliseconds = receivedAtMilliseconds
    self.deleted = deleted
    self.hasAttachments = hasAttachments
  }
}

/// Whether `changer` may make `change` to `original` at `nowMilliseconds`, by
/// the rule every Pigeon client shares: only the original sender, edits for 15
/// minutes and deletes for 24 hours after this device received the original.
public func pigeonCheckMessageChange(
  _ change: PigeonMessageChange, to original: PigeonOriginalMessage, by changer: Data,
  nowMilliseconds: UInt64
) -> MessageChangeVerdict {
  let kind: MessageChangeKind
  switch change {
  case .edit(let emptyText): kind = .edit(emptyText: emptyText)
  case .delete: kind = .delete
  }
  return checkMessageChange(
    change: kind,
    original: OriginalMessageView(
      sender: original.sender, receivedAtMs: original.receivedAtMilliseconds,
      deleted: original.deleted, hasAttachments: original.hasAttachments),
    changer: changer, nowMs: nowMilliseconds)
}
