import Foundation

@testable import Pigeon

extension GroupEventReducer {
  /// Reduces at the current time in a chat that shows read receipts.
  static func reduce(
    _ event: GroupChatEvent, id: String = UUID().uuidString,
    into conversation: inout GroupConversation, localMember: Data
  ) {
    reduce(
      event, id: id, into: &conversation,
      context: GroupReductionContext(
        localMember: localMember, now: Date(), showsReadReceipts: true))
  }
}

extension IncomingGroupMessage {
  static func text(_ text: String, id: String, from sender: Data) -> Self {
    Self(
      id: id, sender: sender, text: text, replyToMessageID: nil, linkPreview: nil,
      attachments: [])
  }
}
