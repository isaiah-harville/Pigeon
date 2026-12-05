import Foundation
import PigeonFFI

extension SessionManager {
  /// Sends this device's card to every contact inside their chat, so they
  /// deliver to the relays it reads now. MLS authenticates the sender, and the
  /// core refuses a card that does not name this device.
  func announceRelayMove() {
    guard let card = myCard else { return }
    let issuedAt = UInt64(Date().timeIntervalSince1970 * 1_000)
    for contact in contacts where contact.requestState == .none {
      do {
        try sendDirectCoreApplication(
          .contactCardUpdate(card: card.card.encoded, issuedAtMilliseconds: issuedAt),
          id: UUID(), to: contact)
      } catch {
        note(.persistenceFailed)
      }
    }
  }

  /// Applies a contact's newer card the way re-adding it would: only where to
  /// deliver changes, and the name, trust, and relationship stay. Returns
  /// whether the update is acknowledged; a card naming anyone else is not.
  func absorbContactCardUpdate(
    _ encoded: Data, issuedAt: UInt64, from contact: Contact
  ) throws -> Bool {
    guard let card = try? ContactCard(bytes: encoded), card.memberID == contact.id,
      let index = contacts.firstIndex(where: { $0.id == contact.id })
    else { return false }
    let current = contacts[index]
    guard issuedAt > current.cardIssuedAt else { return true }
    let updated = Contact(
      card: card.card, displayName: current.displayName, relayURLs: card.relayURLs,
      preferredRelayURL: current.preferredRelayURL.flatMap { url in
        card.relayURLs.contains(url) ? url : nil
      },
      verifiedInPerson: current.verifiedInPerson, requestState: current.requestState,
      introductionSent: current.introductionSent,
      introductionReceived: current.introductionReceived,
      requestCreatedAt: current.requestCreatedAt, rootIdentity: current.rootIdentity,
      cardIssuedAt: issuedAt)
    // Runs inside event absorption, so it calls the core directly rather than
    // through `executeCore`, which would absorb the same events again.
    guard !isIdentityMoveFrozen, let coreClient else { throw PlatformError.Unavailable }
    _ = try coreClient.execute(
      PigeonCoreCommand(
        id: "register-pairwise-contact:\(UUID().uuidString.lowercased())",
        body: .registerPairwiseContact(
          PigeonRegisterPairwiseContact(
            contactCard: card.card.encoded,
            relayURL: (updated.preferredRelayURL ?? updated.relayURLs.first)?.absoluteString ?? "",
            relationship: updated.requestState == .outgoing ? .outgoingRequest : .contact,
            ownRelayURLs: relayURLs.prefix(4).map(\.absoluteString)))))
    contacts[index] = updated
    guard persist() else { throw PlatformError.Unavailable }
    refreshRelay()
    return true
  }
}
