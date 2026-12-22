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
    let contact = merged(added, id: card.memberID, admission: admission)
    if let index = contacts.firstIndex(where: { $0.id == contact.id }) {
      contacts[index] = contact
    } else {
      contacts.append(contact)
    }
    activeConversationIDs.insert(contact.id)
    blockedContacts.removeAll { $0.id == contact.id }
    guard persist() else { return false }
    if inPerson, contact.requestState == .incoming { acceptMessageRequest(from: contact) }
    note(.contactAdded)
    return true
  }

  private func merged(
    _ added: PigeonClientSDK.Contact, id: Data, admission: ContactAdmission
  ) -> Contact {
    var contact = contacts.first { $0.id == id } ?? Contact(added, id: id)
    contact.follow(added)
    contact.verifiedInPerson = contact.verifiedInPerson || admission.verifiedInPerson
    return contact
  }
}
