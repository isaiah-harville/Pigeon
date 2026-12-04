import Foundation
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
}

struct Contact: Identifiable, Equatable {
  let bundle: PigeonIdentityBundle
  var displayName: String
  var relayURLs: [URL] = []
  var preferredRelayURL: URL?
  var prekeyBundle: PigeonPrekeyBundle?
  var pairwiseControlPrekeyBundle: PigeonPrekeyBundle?
  var verifiedInPerson: Bool = true
  var requestState: ContactRequestState = .none
  var introductionSent: Bool = false
  var introductionReceived: Bool = false
  var requestCreatedAt: Date?

  var id: Data { bundle.identityKey }
}
