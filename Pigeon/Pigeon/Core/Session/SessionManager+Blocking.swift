import Foundation
import PigeonFFI

extension SessionManager {
  func isBlocked(memberID: Data) -> Bool {
    blockedContactIDs.contains(memberID)
  }

  /// The member id a group member's root key names, the id blocks are kept by.
  func memberID(forRoot rootIdentity: Data) -> Data? {
    try? memberId(rootPublicKey: rootIdentity)
  }

  /// Blocks a group member whether or not they are a contact. As with
  /// `blockContact`, any chat with them is forgotten and the core refuses
  /// their later KeyPackages. Their messages in shared groups still arrive,
  /// collapsed (`SessionManager+BlockedGroupMembers`).
  func blockGroupMember(rootIdentity: Data) {
    guard rootIdentity != myID, let id = memberID(forRoot: rootIdentity) else { return }
    blockMember(id: id, displayName: groupMemberName(rootIdentity))
  }

  func blockMember(id: Data, displayName: String) {
    if !blockedContactIDs.contains(id) {
      blockedContacts.append(BlockedContact(id: id, displayName: displayName))
    }
    blockCorePairwiseContact(id)
    conversationStore.clear(contactID: id)
    activeConversationIDs.remove(id)
    ephemeralContactIDs.remove(id)
    bluetoothChatIDs.remove(id)
    contacts.removeAll { $0.id == id }
    conversationSettings.remove(.direct(id))
    if persist() { pruneMedia() }
    refreshRelay()
  }
}
