import Foundation

/// What a contact sent, as history records it. Nothing here depends on the
/// engine that received it.
nonisolated enum DirectChatEvent: Equatable {
  case message(IncomingDirectMessage)
  case delivered(messageID: String)
  case reaction(messageID: String, emoji: String?)
  case edited(messageID: String, text: String)
  case deleted(messageID: String)
  case read(messageIDs: [String])
  case typing(Bool)
  case ephemeralChanged(Bool)
  case screenshotNotice(id: String)
  case accepted(id: String)
  case relayRecommendation(id: String, urls: [String])
}

nonisolated struct IncomingDirectMessage: Equatable {
  let id: String
  let text: String
  let sentAt: Date
  let replySnippet: String?
  let linkPreview: MessageLinkPreview?
  let attachments: [MessageAttachment]
}

/// What happened in a group. Members are named by member id.
nonisolated enum GroupChatEvent: Equatable {
  case created(owner: Data)
  case message(IncomingGroupMessage)
  case delivery(messageID: String, GroupDeliverySummary)
  case reaction(messageID: String, emoji: String?, by: Data)
  case edited(messageID: String, text: String, by: Data)
  case deleted(messageID: String, by: Data)
  case read(messageIDs: [String], by: Data)
  case typing(Bool, by: Data)
  case changed(GroupStatusEvent)
  case securityWarning(code: UInt32, evidenceID: Data)
}

nonisolated struct IncomingGroupMessage: Equatable {
  let id: String
  let sender: Data
  let text: String
  let replyToMessageID: String?
  let linkPreview: MessageLinkPreview?
  let attachments: [MessageAttachment]
}
