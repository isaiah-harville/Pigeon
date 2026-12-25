import Foundation
import PigeonClientSDK

/// Replacing a group of devices with one that holds people.
extension SessionManager {
  /// The names of the people whom the new group waits for. The user's own
  /// devices are named one by one.
  func waitedFor(_ group: ChatGroup) -> [String] {
    (group.upgrade?.waitingFor ?? []).reduce(into: []) { names, member in
      let name = isMine(member) ? shownDevice(member) : groupMemberName(member)
      if !names.contains(name) { names.append(name) }
    }
  }

  /// Who is in the old group and not in the new one. Either of them can ask.
  /// A large group takes its people in one by one, so those still to come count
  /// as in.
  func leftOut(of group: ChatGroup) -> GroupLeftOut {
    let old = group.isReplaced ? group : groups.first { $0.groupID == group.replacedGroup }
    guard let old, let new = groups.first(where: { $0.groupID == old.newGroup }) else {
      return GroupLeftOut()
    }
    return GroupLeftOut(
      onlyInOld: old.upgrade?.onlyHere ?? [], inNew: new.members, coming: new.pendingInvitees
    ) { device in
      isMine(device) ? myID : currentChatID(device)
    }
  }

  func hasGroup(_ id: Data?) -> Bool { groups.contains { $0.groupID == id } }

  func replacementNote(for group: ChatGroup) -> String {
    GroupUpgradeText.started(
      by: groupMemberName(group.owner), isMine: isMine(group.owner))
  }

  /// Names one of someone's devices in a sentence.
  func shownDevice(_ member: Data) -> String {
    let device = deviceName(of: member)
    if member == myID { return "this device" }
    if isMine(member) { return "your \(device ?? "other device")" }
    return "\(groupMemberName(member))’s \(device ?? "other device")"
  }

  /// The new group opens by itself once every member's app has answered.
  func upgradeGroup(_ group: ChatGroup) async throws {
    guard linksDevices, isPersistenceHealthy, !isIdentityMoveFrozen else {
      throw GroupMessagingError.inactiveGroup
    }
    try await requireEngine().upgradeGroup(groupId: group.groupID.hexEncoded)
    absorbEngineEvents()
  }

  func cancelGroupUpgrade(_ group: ChatGroup) throws {
    try requireEngine().cancelGroupUpgrade(groupId: group.groupID.hexEncoded)
    absorbEngineEvents()
  }

  /// The new group is as quiet as the old one. The event that names it can come
  /// again, and what the user has set since then stays.
  func keepSettings(ofGroupReplacedBy new: Data) throws {
    guard linksDevices, conversationSettings.entries[.group(new)] == nil,
      let upgrade = try engine?.groupUpgrade(groupId: new.hexEncoded),
      let old = upgrade.otherGroup.flatMap(Data.init(hexEncoded:)),
      conversationSettings.keep(from: .group(old), for: .group(new))
    else { return }
    guard persist() else { throw HistoryError.saveFailed }
  }
}
