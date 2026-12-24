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

/// The app has no screens for linking, so it never turns it on.
nonisolated extension FakeEngine {
  private var noLinking: MessagingError { refused("the app links no devices") }

  func cancelLink() throws { throw noLinking }
  func confirmLink(device _: String) throws { throw noLinking }
  func enterLinkCode(code _: String) throws { throw noLinking }
  func linkedDevices() throws -> [LinkedDevice] { read { $0.linkedDevices } }
  func offerLink() throws -> LinkOffer { throw noLinking }
  func offerLinkAsExisting() throws -> LinkOffer { throw noLinking }
  func pendingLink() throws -> PendingLink? { throw noLinking }
  func readLinkedDevices() throws { throw noLinking }
  func scanLink(scanned _: String) throws { throw noLinking }
  func scanLinkAsNew(scanned _: String) throws { throw noLinking }
  func unlinkDevice(device _: String, keep _: [String]) throws -> Unlinked { throw noLinking }
}
