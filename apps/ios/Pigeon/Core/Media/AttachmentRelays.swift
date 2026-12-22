import Foundation

extension SessionManager {
  /// A group's earlier attachments stay on the relay it used before a change.
  func rememberFormerRelays(changedBy newGroups: [(groupID: Data, relayURL: String)]) {
    for group in groups {
      guard let next = newGroups.first(where: { $0.groupID == group.groupID }),
        next.relayURL != group.relayURL
      else { continue }
      groupConversations[group.groupID, default: GroupConversation(id: group.groupID)]
        .rememberFormerRelay(group.relayURL)
    }
  }
}
