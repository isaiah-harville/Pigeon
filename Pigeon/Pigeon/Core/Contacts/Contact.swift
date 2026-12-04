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

/// A contact named by member id. The root key and its mailbox come from the
/// core once the chat exists; until then the card's mailbox is a hint.
struct Contact: Identifiable, Equatable {
  let card: PigeonContactCard
  var displayName: String
  var relayURLs: [URL] = []
  var preferredRelayURL: URL?
  var verifiedInPerson: Bool
  var requestState: ContactRequestState = .none
  var introductionSent: Bool = false
  var introductionReceived: Bool = false
  var requestCreatedAt: Date?
  /// The contact's ML-DSA-65 root key, known once the chat exists.
  var rootIdentity: Data?

  var id: Data { card.memberID }

  /// Where the core addresses chat envelopes for this contact.
  var mailboxAddress: Data {
    rootIdentity.flatMap { try? PigeonFFI.mailboxAddress(publicKey: $0) } ?? card.mailboxAddress
  }
}
