import Foundation
import PigeonClientSDK

extension SessionManager {
  /// Sets this user's reaction to a group message, or removes it when it is
  /// already `emoji`.
  func toggleGroupReaction(
    _ emoji: String, to entry: GroupChatEntry, in groupID: Data
  ) throws {
    guard let group = groups.first(where: { $0.groupID == groupID }),
      group.isActive(for: myID)
    else { throw GroupMessagingError.inactiveGroup }
    guard
      let index = groupConversations[groupID]?.messages.firstIndex(where: { $0.id == entry.id })
    else { return }
    let current = groupConversations[groupID]?.messages[index].reactions[myID]
    let reaction = current == emoji ? nil : emoji
    try requireEngine().sendGroupReaction(
      groupId: groupID.hexEncoded, messageId: entry.id, reaction: reaction)
    groupConversations[groupID]?.messages[index].reactions[myID] = reaction
    groupConversations[groupID]?.messages[index].unechoedReaction =
      GroupChatEntry.OwnReaction(member: myID, emoji: reaction)
    echoes[groupID, default: []].insert(entry.id)
    guard persist() else { throw HistoryError.saveFailed }
  }
}
