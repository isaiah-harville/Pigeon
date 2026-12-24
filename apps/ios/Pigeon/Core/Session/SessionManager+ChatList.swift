import Foundation

extension SessionManager {
  func isPinned(_ conversation: ConversationID) -> Bool {
    conversationSettings[conversation].pinned
  }

  func isArchived(_ conversation: ConversationID) -> Bool {
    conversationSettings[conversation].archived
  }

  func setPinned(_ pinned: Bool, _ conversation: ConversationID) {
    conversationSettings.setPinned(pinned, conversation)
    persist()
  }

  func setArchived(_ archived: Bool, _ conversation: ConversationID) {
    conversationSettings.setArchived(archived, conversation)
    persist()
  }

  /// 1:1 chats in the main list: not archived, pinned first, then newest.
  var listedChatContacts: [Contact] {
    Self.pinnedFirst(chatContacts.filter { !isArchived(.direct($0.id)) }) { contact in
      isPinned(.direct(contact.id))
    }
  }

  var archivedChatContacts: [Contact] {
    chatContacts.filter { isArchived(.direct($0.id)) }
  }

  /// Live groups in the main list: not archived, pinned first, then newest.
  var listedGroups: [ChatGroup] {
    Self.pinnedFirst(groupsByRecency.filter { !isArchived(.group($0.groupID)) }) { group in
      isPinned(.group(group.groupID))
    }
  }

  var archivedGroups: [ChatGroup] {
    groupsByRecency.filter { isArchived(.group($0.groupID)) }
  }

  private var groupsByRecency: [ChatGroup] {
    groups.filter { !$0.dissolved }.sorted { lhs, rhs in
      let lhsDate = groupConversations[lhs.groupID]?.messages.last?.date ?? .distantPast
      let rhsDate = groupConversations[rhs.groupID]?.messages.last?.date ?? .distantPast
      return lhsDate > rhsDate
    }
  }

  /// A stable partition: pinned items keep their order, ahead of the rest.
  static func pinnedFirst<T>(_ items: [T], isPinned: (T) -> Bool) -> [T] {
    items.filter(isPinned) + items.filter { !isPinned($0) }
  }

  /// Empties a group's history on this device and keeps the group. History
  /// remembers what was cleared, also of messages that it has yet to get back
  /// from the group's relay.
  func clearGroupHistory(_ groupID: Data) {
    guard let conversation = groupConversations[groupID] else { return }
    for entry in conversation.messages where entry.awaitsEcho && entry.kept == nil {
      let kept = KeptRow(message: .group(groupID, entry.id, from: myID))
      guard deleteFromHistory(kept, noteID: entry.id, in: .group(groupID)) else { return }
    }
    guard clearMessages(in: .group(groupID)) else { return }
    groupConversations[groupID]?.messages = []
    echoes[groupID] = nil
    if persist() { pruneMedia() }
  }
}
