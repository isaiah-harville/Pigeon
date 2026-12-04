import Foundation
import PigeonFFI

extension SessionManager {
  @discardableResult
  func addContact(_ card: ContactCard, admission: ContactAdmission) -> Bool {
    guard card.memberID != myMemberID else {
      note(.ownIdentityScanned)
      return false
    }
    let sanitized = DisplayName.sanitize(card.name)
    let displayName = sanitized.isEmpty ? "Unnamed" : sanitized
    var contact = Contact(
      card: card.card, displayName: displayName, relayURLs: card.relayURLs,
      verifiedInPerson: admission.verifiedInPerson,
      requestState: admission.requestState)
    mergeExistingContactState(into: &contact, admission: admission)
    do {
      try registerPairwiseContact(contact)
      try acceptCoreRequestOnDeliberateAdd(&contact)
    } catch {
      return false
    }
    replaceOrAppendContact(contact)
    activeConversationIDs.insert(contact.id)
    guard persist() else { return false }
    if admission == .verifiedInPerson, contact.requestState == .incoming {
      acceptMessageRequest(from: contact)
    }
    refreshRelay()
    note(.contactAdded)
    return true
  }

  /// A KeyPackage from someone not yet in the app makes them an incoming
  /// request in the core: they already hold this device's card. Adding their
  /// card is the user's consent, so the chat opens as a contact.
  private func acceptCoreRequestOnDeliberateAdd(_ contact: inout Contact) throws {
    guard contact.requestState != .incoming,
      let state = try coreClient?.stateSnapshot().pairwiseContacts
        .first(where: { $0.memberID == contact.id }),
      state.relationship == .incomingRequest
    else { return }
    try setCorePairwiseRelationship(.contact, for: contact.id)
    contact.requestState = .none
  }

  private func mergeExistingContactState(
    into contact: inout Contact, admission: ContactAdmission
  ) {
    guard let existing = contacts.first(where: { $0.id == contact.id }) else { return }
    contact.requestState = existing.requestState
    contact.verifiedInPerson = existing.verifiedInPerson || admission.verifiedInPerson
    contact.introductionSent = existing.introductionSent
    contact.introductionReceived = existing.introductionReceived
    contact.requestCreatedAt = existing.requestCreatedAt
    contact.rootIdentity = existing.rootIdentity
    contact.preferredRelayURL = existing.preferredRelayURL.flatMap { url in
      contact.relayURLs.contains(url) ? url : nil
    }
  }

  private func replaceOrAppendContact(_ contact: Contact) {
    if let index = contacts.firstIndex(where: { $0.id == contact.id }) {
      contacts[index] = contact
    } else {
      contacts.append(contact)
    }
  }
}
