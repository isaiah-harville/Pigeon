import Foundation

/// A blocked member's messages in a group still arrive, because every member
/// must process the group's messages to stay in it. They are collapsed rather
/// than shown, raise no alert, count as no unread message, and are left out of
/// previews, quotes, search, reaction counts, and the Photos viewer (ADR 0015). Unblocking shows
/// them again.
extension SessionManager {
  static let blockedGroupMessagePlaceholder = "Message from a blocked person"

  func isFromBlockedMember(_ entry: GroupChatEntry) -> Bool {
    guard !entry.mine, let sender = entry.sender else { return false }
    return isBlocked(memberID: sender)
  }

  /// A group message's text, or the placeholder when a blocked member sent it.
  func groupMessageText(_ entry: GroupChatEntry, text: String) -> String {
    isFromBlockedMember(entry) ? Self.blockedGroupMessagePlaceholder : text
  }

  func groupPhotos(in groupID: Data) -> [ChatPhoto] {
    let shown = groupConversations[groupID]?.visibleMessages.filter { !isFromBlockedMember($0) }
    return ChatPhotos.group(shown ?? [], groupID: groupID)
  }

  func reactionsFromUnblockedMembers(_ reactions: [Data: String]) -> [Data: String] {
    reactions.filter { !isBlocked(memberID: $0.key) }
  }
}
