import Foundation
import PigeonClientSDK

/// People who linked several devices. The app has no accounts and no directory.
nonisolated extension FakeEngine {
  private var noDirectory: MessagingError { refused("the app has no directory") }

  func account() throws -> DirectoryAccount? { throw noDirectory }
  func addPerson(personId _: String) throws -> Person { throw noDirectory }
  func applyDeviceList(signedList _: Data) throws -> Person { throw noDirectory }
  func blockPerson(personId: String, name: String) throws {
    try edit { state in
      state.blocked.append(BlockedMember(memberId: "", name: name, conversationId: personId))
      for device in state.devices(of: personId) { state.contacts[device] = nil }
    }
  }
  func listsToRefresh(id _: String) throws -> [DirectoryAccount] { throw noDirectory }
  func person(personId: String) throws -> Person? {
    read { state in
      guard let person = state.persons[personId] else { return nil }
      return Person(
        personId: personId, account: nil,
        devices: person.devices.map { device in
          PersonDevice(
            memberId: device, name: state.contacts[device]?.name ?? "", addedVersion: nil,
            isConfirmed: true, isRejected: false)
        },
        isVerified: person.devices.allSatisfy { device in
          state.contacts[device]?.trust == .verifiedInPerson
        }, list: nil)
    }
  }
  func pinDirectory(directory _: PinnedDirectory) throws { throw noDirectory }
  func refuseGroupChange(groupId _: String, signer _: String) throws { throw noDirectory }
  func rejectDevice(memberId _: String) throws { throw noDirectory }
  func removePerson(personId: String) throws {
    try edit { state in
      for device in state.devices(of: personId) { state.contacts[device] = nil }
    }
  }
  func setAccount(account _: String) throws { throw noDirectory }
}

/// Tests say what the client answers at each step of a link.
nonisolated extension FakeEngine {
  private var noLinking: MessagingError { refused("the app links no devices") }

  private func link(_ call: String, then pending: PendingLink?) throws {
    try edit { state in
      guard state.readsLinkedDevices else { throw noLinking }
      state.linkCalls.append(call)
      state.pendingLink = pending
    }
  }

  private func waiting() -> PendingLink {
    PendingLink(device: nil, name: "", step: .connecting, expiresAtMs: .max / 2)
  }

  func cancelLink() throws { try link("cancel", then: nil) }
  func hasCopiesToSend() throws -> Bool { read { $0.hasCopiesToSend } }
  func confirmLink(device: String) throws {
    try link("confirm \(device)", then: nil)
    try edit { state in
      state.linkedDevices.append(
        LinkedDevice(device: device, name: "iPad", linkedBy: nil, isThisDevice: false))
    }
  }
  func enterLinkCode(code: String) throws {
    guard code == "123" else { throw refused("that is not the code") }
    try edit { $0.linkCalls.append("code") }
  }
  func linkedDevices() throws -> [LinkedDevice] { read { $0.linkedDevices } }
  func offerLink() throws -> LinkOffer {
    try link("offer", then: waiting())
    return LinkOffer(text: "new", expiresAtMs: 0)
  }
  func offerLinkAsExisting() throws -> LinkOffer {
    try link("offer as existing", then: waiting())
    return LinkOffer(text: "existing", expiresAtMs: 0)
  }
  func pendingLink() throws -> PendingLink? { read { $0.pendingLink } }
  func readLinkedDevices() throws { try edit { $0.readsLinkedDevices = true } }
  func scanLink(scanned: String) throws {
    guard scanned == "new" else { throw refused("that is not the code a new device shows") }
    try link("scan", then: waiting())
  }
  func scanLinkAsNew(scanned: String) throws {
    guard scanned == "existing" else { throw refused("that is not the code of your device") }
    try link("scan as new", then: waiting())
  }
  func unlinkDevice(device: String, keep: [String]) throws -> Unlinked {
    try edit { state in
      guard state.linkedDevices.contains(where: { $0.device == device }) else { throw noLinking }
      let linkers = Dictionary(
        uniqueKeysWithValues: state.linkedDevices.map { ($0.device, $0.linkedBy) })
      func way(to device: String) -> [String] {
        Array(sequence(first: device) { linkers[$0] ?? nil })
      }
      let ownWay = state.linkedDevices.first(where: \.isThisDevice).map { way(to: $0.device) } ?? []
      let gone = state.linkedDevices.map(\.device).filter { other in
        other == device
          || !keep.contains(other) && !ownWay.contains(other) && way(to: other).contains(device)
      }
      state.linkedDevices.removeAll { gone.contains($0.device) }
      return Unlinked(
        devices: gone,
        stillInGroups: state.groups.filter { !Set($0.members).isDisjoint(with: gone) }
          .map(\.groupId),
        notTold: state.contactsNotReadingLinks)
    }
  }
  func groupUpgrade(groupId: String) throws -> GroupUpgrade {
    read { $0.groupUpgrades[groupId] ?? .fake(.notAllowed) }
  }
  func upgradeGroup(groupId: String) async throws {
    try edit { state in
      guard let ready = state.groupUpgrades[groupId], ready.step == .ready else { throw noLinking }
      state.groupUpgrades[groupId] = .fake(
        .started, waitingFor: ready.waitingFor, canCancel: true)
    }
  }
  func cancelGroupUpgrade(groupId: String) throws {
    try edit { state in
      guard let started = state.groupUpgrades[groupId], started.canCancel else { throw noLinking }
      state.groupUpgrades[groupId] = .fake(.ready, waitingFor: started.waitingFor)
    }
  }
}
