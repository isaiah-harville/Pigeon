import Foundation
import PigeonClientSDK

extension SessionManager {
  func isBlocked(memberID: Data) -> Bool {
    blockedContactIDs.contains(memberID)
  }

  /// Blocks a group member whether or not they are a contact. As with
  /// `blockContact`, any chat with them is forgotten and the engine refuses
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
    guard clearMessages(in: .direct(id)) else { return }
    conversationStore.clear(contactID: id)
    activeConversationIDs.remove(id)
    ephemeralContactIDs.remove(id)
    localChatIDs.remove(id)
    contacts.removeAll { $0.id == id }
    conversationSettings.remove(.direct(id))
    guard persist() else { return }
    pruneMedia()
    command { try $0.block(memberId: id.hexEncoded, name: displayName) }
  }

  /// History names a block first, so a crash before the engine heard of it is
  /// settled at the next unlock.
  func blockWhoeverTheEngineMissed() {
    command { engine in
      let known = Set(try engine.blocked().map(\.memberId))
      for contact in blockedContacts where !known.contains(contact.id.hexEncoded) {
        try engine.block(memberId: contact.id.hexEncoded, name: contact.displayName)
      }
    }
  }
}
