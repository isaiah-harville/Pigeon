import Foundation
import PigeonClientSDK

extension SessionManager {
  func isBlocked(memberID: Data) -> Bool {
    blockedContacts.contains { $0.includes(memberID) }
  }

  /// Blocks a group member whether or not they are a contact. As with
  /// `blockContact`, any chat with them is forgotten and the engine refuses
  /// their later KeyPackages. Their messages in shared groups still arrive,
  /// collapsed (`SessionManager+BlockedGroupMembers`).
  func blockGroupMember(_ member: Data) {
    guard !isMine(member) else { return }
    blockMember(id: member, displayName: groupMemberName(member))
  }

  func blockMember(id member: Data, displayName: String) {
    let contact = knownContact(member)
    let id = contact?.id ?? member
    let blocked = BlockedContact(
      id: id, displayName: displayName, devices: contact?.linkedDevices ?? [])
    guard forget(id, as: blocked) else { return }
    command { try Self.block(id, name: displayName, in: $0) }
  }

  /// Notes the block and forgets the chat.
  func forget(_ id: Data, as blocked: BlockedContact) -> Bool {
    if !blockedContactIDs.contains(blocked.id) { blockedContacts.append(blocked) }
    guard clearMessages(in: .direct(id)) else { return false }
    conversationStore.clear(contactID: id)
    activeConversationIDs.remove(id)
    ephemeralContactIDs.remove(id)
    localChatIDs.remove(id)
    contacts.removeAll { $0.id == id }
    conversationSettings.remove(.direct(id))
    guard persist() else { return false }
    pruneMedia()
    return true
  }

  private static func block(
    _ id: Data, name: String, in engine: any MessagingClientProtocol
  ) throws {
    if id.isPersonID {
      try engine.blockPerson(personId: id.hexEncoded, name: name)
    } else {
      try engine.block(memberId: id.hexEncoded, name: name)
    }
  }

  /// History names a block first, so a crash before the engine heard of it is
  /// settled at the next unlock.
  func blockWhoeverTheEngineMissed() {
    command { engine in
      let known = Set(try engine.blocked().flatMap { [$0.memberId, $0.conversationId] })
      for contact in blockedContacts where !known.contains(contact.id.hexEncoded) {
        try Self.block(contact.id, name: contact.displayName, in: engine)
      }
    }
  }
}
