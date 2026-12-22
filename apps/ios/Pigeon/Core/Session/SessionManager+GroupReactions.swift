import Foundation
import PigeonFFI

extension SessionManager {
  /// Sets this user's reaction to a group message, or removes it when it is
  /// already `emoji`. The core echoes the reaction as the same event other
  /// members receive, so the entry updates through the group event reducer.
  @discardableResult
  func toggleGroupReaction(
    _ emoji: String, to entry: GroupChatEntry, in groupID: Data
  ) throws -> PigeonCoreOutput {
    guard let group = groups.first(where: { $0.groupID == groupID }),
      !group.dissolved, group.memberIdentities.contains(myID)
    else { throw GroupMessagingError.inactiveGroup }
    let current = groupConversations[groupID]?.messages.first { $0.id == entry.id }?
      .reactions[myID]
    return try executeCore(
      PigeonCoreCommand(
        id: "send-group-reaction:\(UUID().uuidString.lowercased())",
        body: .sendGroupReaction(
          PigeonSendGroupReaction(
            groupID: groupID, targetMessageID: entry.id,
            reaction: current == emoji ? nil : emoji,
            senderTimestampMilliseconds: Int64(Date().timeIntervalSince1970 * 1_000)))))
  }
}
