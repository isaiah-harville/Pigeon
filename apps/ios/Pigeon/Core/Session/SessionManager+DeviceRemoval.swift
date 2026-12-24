import Foundation
import PigeonClientSDK

/// What is left to do for the user after a device was removed.
struct DeviceRemoval: Equatable {
  /// Other devices that went with it.
  var alsoRemoved: [String] = []
  /// Contacts whose app may go on writing to the device.
  var notTold: [String] = []
  /// Older groups the device owns. It keeps reading them for good.
  var ownedGroups: [Data] = []
  /// Groups it stays in until an admin, or an admin's app, takes it out.
  var otherGroups: [Data] = []
  /// Every open group it was in. It may know their invite links.
  var sharedGroups: [Data] = []
}

enum DeviceRemovalError: Error {
  case failed
}

extension SessionManager {
  /// Another of the user's devices removed this one.
  var isRemovedDevice: Bool { ownDevices.contains { $0.isThisDevice && !$0.isLinked } }

  /// This device first, and the others in the order they were linked.
  var listedOwnDevices: [OwnDevice] {
    ownDevices.filter { $0.isLinked && $0.isThisDevice } + otherOwnDevices
  }

  /// The devices that `device` linked, and those that they linked. They go with
  /// it unless the user keeps them. This device and those it was linked through
  /// always stay.
  func devicesLinked(through device: OwnDevice) -> [OwnDevice] {
    let linkers = Dictionary(
      ownDevices.compactMap { own in own.linkedBy.map { (own.id, $0) } }
    ) { first, _ in first }
    let ownWay = Self.way(to: myID, linkers: linkers)
    return otherOwnDevices.filter { other in
      other.id != device.id && !ownWay.contains(other.id)
        && Self.way(to: other.id, linkers: linkers).contains(device.id)
    }
  }

  private static func way(to device: Data, linkers: [Data: Data]) -> Set<Data> {
    var way: Set<Data> = []
    var next: Data? = device
    while let at = next, way.insert(at).inserted { next = linkers[at] }
    return way
  }

  /// Groups that keep one of `devices` for good if it is removed. In one that holds
  /// people, this device goes on as the owner instead.
  func groupsStuck(with devices: [OwnDevice]) -> [ChatGroup] {
    let ids = Set(devices.map(\.id))
    return groups.filter { group in
      ids.contains(group.owner) && group.members.contains(group.owner) && !group.dissolved
        && !group.isOwned(by: myID) && !group.isReplaced
    }
  }

  /// The caller has asked for Face ID or the passcode.
  func removeOwnDevice(_ device: OwnDevice, keeping kept: [OwnDevice]) throws -> DeviceRemoval {
    guard let engine, !isIdentityMoveFrozen, isPersistenceHealthy,
      otherOwnDevices.contains(where: { $0.id == device.id }),
      cloudHistory?.needsNewKey() != false
    else { throw DeviceRemovalError.failed }
    let done = try engine.unlinkDevice(
      device: device.id.hexEncoded, keep: kept.map(\.id.hexEncoded))
    let removal = removal(of: device, done)
    absorbEngineEvents()
    Task { await cloudHistory?.sync() }
    return removal
  }

  private func removal(of device: OwnDevice, _ done: Unlinked) -> DeviceRemoval {
    let removed = Set(done.devices.compactMap(Data.init(hexEncoded:)))
    let stays = groups.filter { done.stillInGroups.contains($0.groupID.hexEncoded) }
    let notTold = done.notTold.compactMap { Data(hexEncoded: $0) }.compactMap(knownContact)
    let others = ownDevices.filter { removed.contains($0.id) && $0.id != device.id }
    return DeviceRemoval(
      alsoRemoved: others.map(\.shownName),
      notTold: Array(Set(notTold.map(\.displayName))).sorted(),
      ownedGroups: stays.filter { !$0.holdsPeople && removed.contains($0.owner) }.map(\.groupID),
      otherGroups: stays.filter { $0.holdsPeople || !removed.contains($0.owner) }.map(\.groupID),
      sharedGroups: groups.filter { !$0.isClosed && $0.members.contains(where: removed.contains) }
        .map(\.groupID))
  }
}
