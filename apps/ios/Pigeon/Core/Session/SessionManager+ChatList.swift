import Foundation
import PigeonFFI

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
  var listedGroups: [PigeonGroupState] {
    Self.pinnedFirst(groupsByRecency.filter { !isArchived(.group($0.groupID)) }) { group in
      isPinned(.group(group.groupID))
    }
  }

  var archivedGroups: [PigeonGroupState] {
    groupsByRecency.filter { isArchived(.group($0.groupID)) }
  }

  private var groupsByRecency: [PigeonGroupState] {
    groups.filter { !$0.dissolved }.sorted { lhs, rhs in
      let lhsDate = groupConversations[lhs.groupID]?.visibleMessages.last?.date ?? .distantPast
      let rhsDate = groupConversations[rhs.groupID]?.visibleMessages.last?.date ?? .distantPast
      return lhsDate > rhsDate
    }
  }

  /// A stable partition: pinned items keep their order, ahead of the rest.
  static func pinnedFirst<T>(_ items: [T], isPinned: (T) -> Bool) -> [T] {
    items.filter(isPinned) + items.filter { !isPinned($0) }
  }

  /// Empties a group's history on this device and keeps the group. Message
  /// entries stay as blank tombstones, because the group's later reactions
  /// and receipts name them; everything up to now is hidden.
  func clearGroupHistory(_ groupID: Data) {
    guard var conversation = groupConversations[groupID] else { return }
    conversation.clearHistory(through: Date())
    groupConversations[groupID] = conversation
    if persist() { pruneMedia() }
  }
}
