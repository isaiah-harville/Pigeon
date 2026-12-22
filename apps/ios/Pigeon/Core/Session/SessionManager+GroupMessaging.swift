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
    _ text: String, in group: PigeonGroupState, replyToMessageID: String?,
    linkPreview: PigeonLinkPreview?
  ) throws -> PigeonCoreOutput {
    try sendGroupMessage(
      text, in: group, replyToMessageID: replyToMessageID, linkPreview: linkPreview,
      attachments: [])
  }

  @discardableResult
  func sendGroupMessage(
    _ text: String,
    in group: PigeonGroupState,
    replyToMessageID: String?,
    linkPreview: PigeonLinkPreview?,
    attachments: [PigeonAttachmentPointer]
  ) throws -> PigeonCoreOutput {
    let body = Data(text.utf8)
    let hasText = !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    guard hasText || !attachments.isEmpty, body.count <= Self.maximumGroupMessageBytes
    else { throw GroupMessagingError.invalidMessage }
    guard !group.dissolved, group.memberIdentities.contains(myID) else {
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
            replyToMessageID: replyToMessageID, linkPreview: linkPreview,
            attachments: attachments))))
  }
}
