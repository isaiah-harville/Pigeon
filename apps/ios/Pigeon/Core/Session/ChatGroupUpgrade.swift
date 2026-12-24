import Foundation
import PigeonClientSDK

/// How far a group of devices is with being replaced by one that holds people.
nonisolated struct ChatGroupUpgrade: Equatable {
  let step: GroupUpgradeStep
  /// Whose app cannot follow yet or has not answered. Only the device that can
  /// start, or has, knows.
  let waitingFor: [Data]
  /// The new group, or in the new group the old one.
  let otherGroup: Data?
  /// Devices in this group and not in the other one.
  let onlyHere: [Data]
  let canCancel: Bool
}

extension ChatGroupUpgrade {
  init(_ upgrade: GroupUpgrade) {
    self.init(
      step: upgrade.step, waitingFor: upgrade.waitingFor.compactMap(Data.init(hexEncoded:)),
      otherGroup: upgrade.otherGroup.flatMap(Data.init(hexEncoded:)),
      onlyHere: upgrade.onlyHere.compactMap(Data.init(hexEncoded:)),
      canCancel: upgrade.canCancel)
  }
}

nonisolated extension ChatGroup {
  /// Another group took this one's place, and nobody can write here.
  var isReplaced: Bool { upgrade?.step == .upgraded }
  var isBeingReplaced: Bool { upgrade?.step == .started && !dissolved }
  var canBeUpgraded: Bool { upgrade?.step == .ready && !dissolved }
  /// Whether another of the owner's devices can leave the owner behind. An upgrade
  /// that the owner began can be started again here once the owner is removed.
  var canLeaveOwnerBehind: Bool { canBeUpgraded || isBeingReplaced }
  var isClosed: Bool { dissolved || isReplaced }

  /// The group that this one took the place of.
  var replacedGroup: Data? { upgrade?.step == .notNeeded ? upgrade?.otherGroup : nil }
  var newGroup: Data? { isReplaced ? upgrade?.otherGroup : nil }
}

/// Who did not come along to the new group.
nonisolated struct GroupLeftOut: Equatable {
  /// One device of each person who has none in the new group.
  var people: [Data] = []
  /// Devices whose person is in the new group with another one.
  var devices: [Data] = []

  var isEmpty: Bool { people.isEmpty && devices.isEmpty }
}

nonisolated extension GroupLeftOut {
  /// `person` names whoever is behind a device.
  init(onlyInOld: [Data], inNew: [Data], coming: [Data], person: (Data) -> Data) {
    let present = Set(inNew.map(person))
    var named: Set<Data> = []
    for device in onlyInOld where !coming.contains(device) {
      let owner = person(device)
      if present.contains(owner) {
        devices.append(device)
      } else if named.insert(owner).inserted {
        people.append(device)
      }
    }
  }
}
