import Foundation
import PigeonClientSDK

/// The app has no accounts and no directory, so it never asks the engine for one.
nonisolated extension FakeEngine {
  private var noDirectory: MessagingError { refused("the app has no directory") }

  func account() throws -> DirectoryAccount? { throw noDirectory }
  func addPerson(personId _: String) throws -> Person { throw noDirectory }
  func applyDeviceList(signedList _: Data) throws -> Person { throw noDirectory }
  func blockPerson(personId _: String, name _: String) throws { throw noDirectory }
  func listsToRefresh(id _: String) throws -> [DirectoryAccount] { throw noDirectory }
  func person(personId _: String) throws -> Person? { throw noDirectory }
  func pinDirectory(directory _: PinnedDirectory) throws { throw noDirectory }
  func refuseGroupChange(groupId _: String, signer _: String) throws { throw noDirectory }
  func rejectDevice(memberId _: String) throws { throw noDirectory }
  func removePerson(personId _: String) throws { throw noDirectory }
  func setAccount(account _: String) throws { throw noDirectory }
}

/// The app has no screens for linking, so it never turns it on.
nonisolated extension FakeEngine {
  private var noLinking: MessagingError { refused("the app links no devices") }

  func cancelLink() throws { throw noLinking }
  func confirmLink(device _: String) throws { throw noLinking }
  func enterLinkCode(code _: String) throws { throw noLinking }
  func linkedDevices() throws -> [LinkedDevice] { throw noLinking }
  func offerLink() throws -> LinkOffer { throw noLinking }
  func offerLinkAsExisting() throws -> LinkOffer { throw noLinking }
  func pendingLink() throws -> PendingLink? { throw noLinking }
  func readLinkedDevices() throws { throw noLinking }
  func scanLink(scanned _: String) throws { throw noLinking }
  func scanLinkAsNew(scanned _: String) throws { throw noLinking }
  func unlinkDevice(device _: String, keep _: [String]) throws -> Unlinked { throw noLinking }
}
