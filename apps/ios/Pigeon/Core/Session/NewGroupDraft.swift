import Foundation

/// What the user starts from when a new group has to take an older one's place.
struct NewGroupDraft: Identifiable, Equatable {
  /// The older group.
  let id: Data
  let name: String
  /// Contacts who can be in it right away.
  let members: Set<Data>
  /// Everyone else from the older group, by name.
  let missing: [String]
}

extension SessionManager {
  /// Whether someone can be put into a group at once.
  func canStartGroup(with contact: Contact) -> Bool {
    contact.requestState == .none && contact.hasOpenChat
      && (contact.preferredRelayURL != nil || !contact.relayURLs.isEmpty)
  }

  /// A new group of the same people and `added`. Blocked people are left out.
  func newGroupDraft(from group: ChatGroup, adding added: Data?) -> NewGroupDraft {
    var members: Set<Data> = []
    var missing: [String] = []
    for member in group.members + [added].compactMap(\.self)
    where !isMine(member) && !isBlocked(memberID: member) {
      if let contact = knownContact(member), canStartGroup(with: contact) {
        members.insert(contact.id)
      } else {
        let name = groupMemberName(member)
        if !missing.contains(name) { missing.append(name) }
      }
    }
    return NewGroupDraft(id: group.groupID, name: group.name, members: members, missing: missing)
  }
}
