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
    blockedContacts.removeAll { $0.id == contact.id }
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

extension SessionManager {
  func removeCorePairwiseContact(_ memberID: Data) {
    executeContactCommand(
      "remove-pairwise-contact", memberID, .removePairwiseContact(memberID: memberID))
  }

  /// The core then drops the member's KeyPackages, so they cannot reopen a chat.
  func blockCorePairwiseContact(_ memberID: Data) {
    executeContactCommand(
      "block-pairwise-contact", memberID, .blockPairwiseContact(memberID: memberID))
  }

  func unblockCorePairwiseContact(_ memberID: Data) {
    executeContactCommand(
      "unblock-pairwise-contact", memberID, .unblockPairwiseContact(memberID: memberID))
  }

  private func executeContactCommand(
    _ prefix: String, _ memberID: Data, _ body: PigeonCoreCommand.Body
  ) {
    guard coreClient != nil else { return }
    do {
      try executeCore(
        PigeonCoreCommand(
          id: Self.coreCommandID(
            prefix, "\(memberID.hexEncoded):\(UUID().uuidString.lowercased())"),
          body: body))
    } catch {
      note(.persistenceFailed)
    }
  }
}
