import Foundation
import PigeonClientSDK

/// What an owner or admin changes about a group.
enum GroupAction: Equatable {
  case add(Data)
  case remove(Data)
  case promote(Data)
  case demote(Data)
  case rename(String)
  case leave
  case dissolve
}

extension SessionManager {
  func createGroup(name: String, memberIDs: Set<Data>, relayURL: URL) async throws {
    guard Self.isValidGroupName(name) else { throw GroupCreationError.invalidName }
    guard memberIDs.count < Self.maximumGroupMembers, !memberIDs.contains(myID)
    else { throw GroupCreationError.invalidRoster }
    guard GroupRelayEndpoint.url(for: relayURL, path: "/group/ws") != nil
    else { throw GroupCreationError.invalidRelay }
    let reachable = memberIDs.filter { memberID in
      contacts.contains { $0.id == memberID && $0.requestState == .none && $0.hasOpenChat }
    }
    guard reachable.count == memberIDs.count else { throw GroupCreationError.unreachableMember }
    do {
      try await requireEngine().createGroup(
        name: name, memberIds: memberIDs.map(\.hexEncoded).sorted(),
        relayUrl: relayURL.absoluteString)
    } catch MessagingError.Relay {
      throw GroupCreationError.relayUnreachable
    }
    absorbEngineEvents()
  }

  func changeGroup(_ group: ChatGroup, _ action: GroupAction) throws {
    guard !group.dissolved else { throw GroupMessagingError.inactiveGroup }
    let engine = try requireEngine()
    let groupID = group.groupID.hexEncoded
    switch action {
    case .add(let member): try engine.addGroupMember(groupId: groupID, memberId: member.hexEncoded)
    case .remove(let member):
      try engine.removeGroupMember(groupId: groupID, memberId: member.hexEncoded)
    case .promote(let member):
      try engine.promoteGroupAdmin(groupId: groupID, memberId: member.hexEncoded)
    case .demote(let member):
      try engine.demoteGroupAdmin(groupId: groupID, memberId: member.hexEncoded)
    case .rename(let name):
      guard Self.isValidGroupName(name) else { throw GroupCreationError.invalidName }
      try engine.renameGroup(groupId: groupID, name: name)
    case .leave: try engine.leaveGroup(groupId: groupID)
    case .dissolve: try engine.dissolveGroup(groupId: groupID)
    }
    absorbEngineEvents()
  }

  private static func isValidGroupName(_ name: String) -> Bool {
    name.precomposedStringWithCanonicalMapping == name
      && name == name.trimmingCharacters(in: .whitespacesAndNewlines)
      && !name.isEmpty
      && !name.contains("  ")
      && name.unicodeScalars.count <= 64
      && name.utf8.count <= 256
  }
}
