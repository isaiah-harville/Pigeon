import Foundation
import PigeonClientSDK
import PigeonFFI

enum ContactRequestState: String, Codable {
  case none
  case incoming
  case outgoing
}

enum ContactAdmission {
  case verifiedInPerson
  case unverified
  case outgoingRequest

  var verifiedInPerson: Bool { self == .verifiedInPerson }
  var requestState: ContactRequestState { self == .outgoingRequest ? .outgoing : .none }
}

struct BlockedContact: Identifiable, Equatable {
  let id: Data
  let displayName: String
  /// Member ids, when `id` names a person with several.
  var devices: [Data] = []

  func includes(_ memberID: Data) -> Bool { id == memberID || devices.contains(memberID) }
}

/// A contact named by member id, or by a person id once they linked a second
/// device. The engine decides the relationship and the
/// relays; the name and whether they were verified in person are this app's.
struct Contact: Identifiable, Equatable {
  var id: Data
  /// Every device the person has or had, by member id. Empty for a contact who
  /// is named by the member id of their only device.
  var linkedDevices: [Data] = []
  /// The card a version before 2.6 stored, which moves the contact into the
  /// engine. Nil for anyone the engine added.
  var card: PigeonContactCard?
  var displayName: String
  var relayURLs: [URL] = []
  var preferredRelayURL: URL?
  var verifiedInPerson: Bool
  var requestState: ContactRequestState = .none
  var introductionSent: Bool = false
  var introductionReceived: Bool = false
  var requestCreatedAt: Date?
  /// Their app has answered, so messages reach them and groups can add them.
  var hasOpenChat = false
  /// `issuedAtMilliseconds` of the newest card update a version before 2.6
  /// applied from this contact.
  var cardIssuedAt: UInt64 = 0

  /// Stays the same when `id` changes, so an open chat stays open.
  var firstDevice: Data { linkedDevices.first ?? id }
  var devices: [Data] { linkedDevices.isEmpty ? [id] : linkedDevices }
}
