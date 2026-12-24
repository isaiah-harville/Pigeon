import Foundation
import PigeonClientSDK

extension SessionManager {
  /// The engine takes the card first: a crash after that leaves a contact
  /// this list lacks, and adding the card again finishes it.
  @discardableResult
  func addContact(_ card: ContactCard, admission: ContactAdmission) -> Bool {
    guard card.memberID != myMemberID else {
      note(.ownIdentityScanned)
      return false
    }
    let inPerson = admission.verifiedInPerson
    var added: PigeonClientSDK.Contact?
    let taken = command { engine in
      let contact = try engine.addContact(card: card.encoded(), mutual: inPerson)
      if inPerson { try engine.markVerified(memberId: contact.memberId) }
      added = contact
    }
    guard taken, let added else { return false }
    let contact = merged(
      added, id: Data(hexEncoded: added.conversationId) ?? card.memberID, admission: admission)
    if let index = contactIndex(contact.id) {
      contacts[index] = contact
    } else {
      contacts.append(contact)
    }
    activeConversationIDs.insert(contact.id)
    blockedContacts.removeAll { $0.includes(card.memberID) || $0.id == contact.id }
    guard (try? takeRestoredChat(for: contact.id)) != nil, persist() else { return false }
    if inPerson, contact.requestState == .incoming { acceptMessageRequest(from: contact) }
    note(.contactAdded)
    return true
  }

  private func merged(
    _ added: PigeonClientSDK.Contact, id: Data, admission: ContactAdmission
  ) -> Contact {
    var contact = knownContact(id) ?? Contact(added, id: id)
    if contact.id.isPersonID, let engine {
      let states = try? Self.devices(of: contact.id, in: engine)
      contact.follow(states ?? [added])
      let person = try? engine.person(personId: contact.id.hexEncoded)
      contact.verifiedInPerson = person?.isVerified ?? false
    } else {
      contact.follow([added])
      contact.verifiedInPerson = contact.verifiedInPerson || admission.verifiedInPerson
    }
    return contact
  }
}
