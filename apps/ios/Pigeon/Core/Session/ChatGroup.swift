import Foundation

/// A group as the app shows it. Members are named by member id.
nonisolated struct ChatGroup: Equatable {
  let groupID: Data
  let name: String
  let relayURL: String
  let owner: Data
  let admins: [Data]
  let members: [Data]
  /// Who the members are, in a group that holds people. Empty in one that holds
  /// devices.
  let people: [GroupMember]
  /// Invitees this device still adds, one at a time, to a group too large to
  /// create at once.
  let pendingInvitees: [Data]
  let epoch: UInt64
  let dissolved: Bool
  /// This user asked to leave, and no admin has answered yet.
  let isLeaving: Bool
  /// Nil in an app that links no devices.
  var upgrade: ChatGroupUpgrade?

  var holdsPeople: Bool { !people.isEmpty }

  func isActive(for member: Data) -> Bool { !isClosed && members.contains(member) }

  /// Every device of the owner's has the role, in a group that holds people.
  func isOwned(by member: Data) -> Bool {
    owner == member || people.contains { $0.role == .owner && $0.devices.contains(member) }
  }

  /// The people, or in a group that holds devices each of them on its own.
  var roster: [GroupMember] {
    guard people.isEmpty else { return people }
    return members.map { member in
      GroupMember(
        id: member, devices: [member], expectedDevices: 0,
        role: member == owner ? .owner : admins.contains(member) ? .admin : .member,
        isConfirmed: true)
    }
  }
}

/// One line of a group's member list.
nonisolated struct GroupMember: Identifiable, Equatable {
  enum Role {
    case owner
    case admin
    case member
  }

  /// A person id, or the member id of someone's only device.
  let id: Data
  /// The devices of theirs in the group. Empty for a while when their only one
  /// was replaced.
  let devices: [Data]
  /// How many more of their devices join by themselves.
  let expectedDevices: Int
  let role: Role
  /// Whether one of the devices has said that the others are the same person's.
  /// Until then only an admin says so.
  let isConfirmed: Bool
}

nonisolated enum GroupMemberAction {
  case promote
  case demote
  case remove
}

nonisolated extension ChatGroup {
  /// What `me` may do to a member. It reaches all of their devices in a group
  /// that holds people. Nobody is taken out of a group of `smallest`.
  func actions(on member: GroupMember, by me: Data, smallest: Int) -> [GroupMemberAction] {
    guard admins.contains(me), !isClosed, member.role != .owner, !member.devices.isEmpty,
      !member.devices.contains(me)
    else { return [] }
    let role: GroupMemberAction = member.role == .admin ? .demote : .promote
    return roster.count > smallest ? [role, .remove] : [role]
  }
}
