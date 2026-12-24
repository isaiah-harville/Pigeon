import Foundation
import PigeonClientSDK
import PigeonFFI

@testable import Pigeon

nonisolated extension FakeEngine {
  func addContact(card: String, mutual: Bool) throws -> PigeonClientSDK.Contact {
    guard let bytes = Data(base64Encoded: card) else { throw refused("not a card") }
    let card = try PigeonContactCard(decoding: bytes)
    let member = card.memberID.hexEncoded
    return try edit { state in
      state.blocked.removeAll { $0.memberId == member }
      if var known = state.contacts[member] {
        known.relays = card.relayURLs
        if known.relationship == .incomingRequest {
          known.relationship = .contact
          state.send(.accepted(UUID().uuidString), to: member)
        }
        state.contacts[member] = known
        return known
      }
      let contact = PigeonClientSDK.Contact.fake(
        ContactRef(memberId: member, name: card.name), relays: card.relayURLs,
        mutual ? .contact : .outgoingRequest)
      state.contacts[member] = contact
      state.send(.hello, to: member)
      return contact
    }
  }

  func addVouchedContact(card _: Data, directory _: String, account _: String) throws
    -> PigeonClientSDK.Contact
  { throw refused("the app has no directory") }

  func contacts() throws -> [PigeonClientSDK.Contact] { read { Array($0.contacts.values) } }
  func requests() throws -> [PigeonClientSDK.Contact] {
    try contacts().filter { $0.relationship == .incomingRequest }
  }

  func block(memberId: String, name: String?) throws {
    try edit { state in
      state.blocked.append(
        BlockedMember(memberId: memberId, name: name ?? "", conversationId: memberId))
      state.contacts[memberId] = nil
      state.introductions.remove(memberId)
    }
  }

  func unblock(memberId: String) throws {
    try edit { $0.blocked.removeAll { [$0.memberId, $0.conversationId].contains(memberId) } }
  }

  func blocked() throws -> [BlockedMember] { read(\.blocked) }
  func isBlocked(memberId: String) throws -> Bool {
    try blocked().contains { $0.memberId == memberId }
  }

  func acceptRequest(memberId: String) throws -> String {
    try edit { state in
      guard state.contacts[memberId]?.relationship == .incomingRequest else {
        throw refused("no request")
      }
      state.contacts[memberId]?.relationship = .contact
      let id = UUID().uuidString
      state.send(.accepted(id), to: memberId, messageID: id)
      return id
    }
  }

  func declineRequest(memberId: String) throws { try removeContact(memberId: memberId) }

  func removeContact(memberId: String) throws {
    try edit { state in
      guard state.contacts[memberId] != nil else {
        throw MessagingError.Unknown(message: "no such contact")
      }
      state.contacts[memberId] = nil
      state.introductions.remove(memberId)
      state.waiting[memberId] = nil
    }
  }

  func makeRequest(memberId: String) throws {
    try edit { state in
      guard state.contacts[memberId]?.relationship == .contact else {
        throw refused("not a contact")
      }
      state.contacts[memberId]?.relationship = .outgoingRequest
    }
  }

  func markVerified(memberId: String) throws {
    try edit { state in
      guard state.contacts[memberId] != nil else {
        throw MessagingError.Unknown(message: "no such contact")
      }
      state.contacts[memberId]?.trust = .verifiedInPerson
    }
  }

  func renameContact(memberId: String, name: String) throws {
    try edit { $0.contacts[memberId]?.name = name }
  }

  func safetyNumber(memberId _: String) throws -> String { "" }

  func setPreferredRelay(memberId: String, relay: String?) throws {
    try edit { state in
      guard relay.map({ state.contacts[memberId]?.relays.contains($0) == true }) ?? true else {
        throw refused("not one of their relays")
      }
      state.contacts[memberId]?.preferredRelay = relay
    }
  }

  func setEphemeral(memberId: String, enabled: Bool) throws -> String {
    try apply(to: memberId) { .ephemeralChanged(by: $0, enabled: enabled) }
  }
}
