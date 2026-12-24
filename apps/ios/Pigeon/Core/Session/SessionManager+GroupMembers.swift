import Foundation

struct GroupMemberDevice: Identifiable, Equatable {
  let id: Data
  let name: String
}

/// Who a group's member list shows.
extension SessionManager {
  /// Apps that link no devices keep a group at three members or more.
  func smallestGroup(_ group: ChatGroup) -> Int {
    linksDevices || group.holdsPeople ? 1 : 3
  }

  func peopleCount(in group: ChatGroup) -> Int {
    group.holdsPeople ? group.people.count : peopleCount(group.members)
  }

  func isMine(_ member: GroupMember) -> Bool { member.devices.contains(where: isMine) }

  func name(of member: GroupMember) -> String {
    let names = member.devices + [member.id]
    let known = names.first { isMine($0) || knownContact($0) != nil || isBlocked(memberID: $0) }
    return groupMemberName(known ?? names[0])
  }

  /// The devices to list under a member. Someone's only device is left out
  /// unless it has a name.
  func listedDevices(of member: GroupMember) -> [GroupMemberDevice] {
    member.devices.compactMap { device in
      let unnamed = member.devices.count > 1 ? "Device \(device.prefix(3).hexEncoded)" : nil
      return (deviceName(of: device) ?? unnamed).map { GroupMemberDevice(id: device, name: $0) }
    }
  }

  /// Someone who is no contact is blocked one device at a time.
  func blockGroupMember(_ member: GroupMember) {
    for device in member.devices where !isBlocked(memberID: device) { blockGroupMember(device) }
  }

  func unblockGroupMember(_ member: GroupMember) {
    for device in member.devices where isBlocked(memberID: device) { unblockContact(id: device) }
  }

  func isBlocked(_ member: GroupMember) -> Bool {
    member.devices.contains(where: isBlocked(memberID:))
  }
}
