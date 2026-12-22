import Foundation

extension SessionManager {
  func isBlocked(memberID: Data) -> Bool {
    blockedContactIDs.contains(memberID)
  }

  /// Blocks a group member whether or not they are a contact. As with
  /// `blockContact`, any chat with them is forgotten and the core refuses
  /// their later KeyPackages. Their messages in shared groups still arrive,
  /// collapsed (`SessionManager+BlockedGroupMembers`).
  func blockGroupMember(_ member: Data) {
    guard member != myID else { return }
    blockMember(id: member, displayName: groupMemberName(member))
  }

  func blockMember(id: Data, displayName: String) {
    if !blockedContactIDs.contains(id) {
      blockedContacts.append(BlockedContact(id: id, displayName: displayName))
    }
    blockCorePairwiseContact(id)
    conversationStore.clear(contactID: id)
    activeConversationIDs.remove(id)
    ephemeralContactIDs.remove(id)
    localChatIDs.remove(id)
    contacts.removeAll { $0.id == id }
    conversationSettings.remove(.direct(id))
    if persist() { pruneMedia() }
  }
}
