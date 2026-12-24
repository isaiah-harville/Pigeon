import Foundation

/// A group as the app shows it. Members are named by member id.
nonisolated struct ChatGroup: Equatable {
  let groupID: Data
  let name: String
  let relayURL: String
  let owner: Data
  let admins: [Data]
  let members: [Data]
  /// The devices of the owner's that share the role, in a group that holds people.
  let ownersDevices: [Data]
  /// Invitees this device still adds, one at a time, to a group too large to
  /// create at once.
  let pendingInvitees: [Data]
  let epoch: UInt64
  let dissolved: Bool
  /// This user asked to leave, and no admin has answered yet.
  let isLeaving: Bool

  func isActive(for member: Data) -> Bool { !dissolved && members.contains(member) }
}
