import Foundation
import PigeonFFI

extension SessionManager {
  static let maximumGroupMessageBytes = 64 * 1024

  enum GroupMessagingError: Error, Equatable {
    case invalidMessage
    case inactiveGroup
  }

  @discardableResult
  func sendGroupMessage(
    _ text: String, in group: ChatGroup, replyToMessageID: String?,
    linkPreview: MessageLinkPreview?
  ) throws -> PigeonCoreOutput {
    try sendGroupMessage(
      text, in: group, replyToMessageID: replyToMessageID, linkPreview: linkPreview,
      attachments: [])
  }

  @discardableResult
  func sendGroupMessage(
    _ text: String,
    in group: ChatGroup,
    replyToMessageID: String?,
    linkPreview: MessageLinkPreview?,
    attachments: [PigeonAttachmentPointer]
  ) throws -> PigeonCoreOutput {
    let body = Data(text.utf8)
    let hasText = !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    guard hasText || !attachments.isEmpty, body.count <= Self.maximumGroupMessageBytes
    else { throw GroupMessagingError.invalidMessage }
    guard group.isActive(for: myID) else {
      throw GroupMessagingError.inactiveGroup
    }
    stopTyping(in: .group(group.groupID))
    let commandID = "send-group-message:\(UUID().uuidString.lowercased())"
    return try executeCore(
      PigeonCoreCommand(
        id: commandID,
        body: .sendGroupMessage(
          PigeonSendGroupMessage(
            groupID: group.groupID,
            messageID: commandID,
            body: body,
            senderTimestampMilliseconds: Int64(Date().timeIntervalSince1970 * 1_000),
            replyToMessageID: replyToMessageID, linkPreview: linkPreview?.forCore,
            attachments: attachments))))
  }
}
