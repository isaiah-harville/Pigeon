import Foundation

extension SessionManager {
  /// A message still waiting to go out cannot be deleted: the core would
  /// still send it.
  func canDeleteForMe(_ message: ChatMessage) -> Bool {
    !message.pending
  }

  /// Removes a message from this device only. The other side keeps its copy.
  func deleteForMe(_ message: ChatMessage, in contact: Contact) {
    guard canDeleteForMe(message) else { return }
    conversationStore.remove(messageID: message.id, contactID: contact.id)
    if persist() { pruneMedia() }
  }

  /// Blanks a group message on this device only. The entry stays as a
  /// tombstone because the group's reactions and receipts name it.
  func deleteGroupMessageForMe(_ entryID: String, in groupID: Data) {
    guard var conversation = groupConversations[groupID],
      let index = conversation.messages.firstIndex(where: { $0.id == entryID }),
      case .message = conversation.messages[index].content
    else { return }
    conversation.messages[index].content = .deleted
    conversation.messages[index].reactions = [:]
    conversation.messages[index].attachments = []
    groupConversations[groupID] = conversation
    if persist() { pruneMedia() }
  }

  /// The text a group reply quotes, or nil when the target is gone.
  func groupQuote(_ messageID: String, in groupID: Data) -> String? {
    guard let entry = groupConversations[groupID]?.messages.first(where: { $0.id == messageID }),
      case .message(let text, _) = entry.content
    else { return nil }
    let shown = groupMessageText(entry, text: text)
    let oneLine = shown.split(whereSeparator: \.isNewline).joined(separator: " ")
    return oneLine.count > 80 ? String(oneLine.prefix(80)) + "…" : oneLine
  }
}
