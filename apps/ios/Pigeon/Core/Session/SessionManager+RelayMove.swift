import CryptoKit
import Foundation
import PigeonClientSDK
import PigeonFFI

extension SessionManager {
  /// Advertises the configured relays this build can use. Any change, from
  /// the user or from a relay found incompatible, is a move contacts must
  /// hear about, or they keep delivering to a relay this device left out.
  func advertiseRelays(excluding incompatible: Set<URL>) {
    let advertised = RelayTransport.advertisedRelays(
      configured: RelaySettings.urls(), excluding: incompatible)
    if advertised != relayURLs {
      relayURLs = advertised
      var dropped = RelaySettings.droppedRelays
      dropped.moved()
      RelaySettings.droppedRelays = dropped
    }
    announceRelayMove()
  }

  /// Sends this device's card to every contact inside their chat, so they
  /// deliver to the relays it reads now, if the newest relay change has not
  /// been announced yet. MLS authenticates the sender, and the core refuses a
  /// card that does not name this device. Dropped relays then wait for every
  /// update's receipt; until every update is sent, nothing says who may still
  /// deposit on them, so a failed send leaves the change pending for the next
  /// launch. Before the store loads there are no contacts to send to, so
  /// the change waits for `attachStore`.
  func announceRelayMove() {
    guard isUnlocked, let move = RelaySettings.droppedRelays.pendingMove, let card = myCard
    else { return }
    let issuedAt = UInt64(Date().timeIntervalSince1970 * 1_000)
    var sent: Set<String> = []
    var complete = true
    for contact in contacts where contact.requestState == .none {
      let id = Self.cardUpdateID(move: move, contact: contact.id)
      do {
        try sendDirectCoreApplication(
          .contactCardUpdate(card: card.card.encoded, issuedAtMilliseconds: issuedAt),
          id: id, to: contact)
        sent.insert(id.uuidString)
      } catch {
        note(.persistenceFailed)
        complete = false
      }
    }
    guard complete else { return }
    var dropped = RelaySettings.droppedRelays
    dropped.announced(sent)
    RelaySettings.droppedRelays = dropped
  }

  /// The same for every attempt at announcing `move`, so the core, which
  /// applies a command id once, drops a repeat for a contact already sent it.
  private static func cardUpdateID(move: UUID, contact: Data) -> UUID {
    let digest = SHA256.hash(
      data: Data("pigeon/card-update-id/v1".utf8) + Data(move.uuidString.utf8) + contact)
    var bytes = Array(digest.prefix(16))
    bytes[6] = (bytes[6] & 0x0f) | 0x40
    bytes[8] = (bytes[8] & 0x3f) | 0x80
    return bytes.withUnsafeBufferPointer { NSUUID(uuidBytes: $0.baseAddress) as UUID }
  }

  /// The dropped relays still worth reading.
  var drainingRelayURLs: [URL] { RelaySettings.droppedRelays.reading(now: Date()) }

  /// Notes a delivery receipt. Returns whether it was for a card update,
  /// which has no message in any chat.
  func noteCardUpdateDelivered(_ messageID: String) -> Bool {
    var dropped = RelaySettings.droppedRelays
    guard dropped.delivered(messageID) else { return false }
    RelaySettings.droppedRelays = dropped
    return true
  }

  /// A dropped relay had nothing left for this mailbox. Returns whether to
  /// stop reading it.
  func relayDrained(_ url: URL) -> Bool {
    var dropped = RelaySettings.droppedRelays
    guard dropped.drained(url, now: Date()) else { return false }
    RelaySettings.droppedRelays = dropped
    publishSpoolConfiguration()
    return true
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
    let registered = try dropIfRefused {
      _ = try coreClient.execute(
        PigeonCoreCommand(
          id: "register-pairwise-contact:\(UUID().uuidString.lowercased())",
          body: .registerPairwiseContact(
            PigeonRegisterPairwiseContact(
              contactCard: card.card.encoded,
              relayURL: (updated.preferredRelayURL ?? updated.relayURLs.first)?.absoluteString
                ?? "",
              relationship: updated.requestState == .outgoing ? .outgoingRequest : .contact,
              ownRelayURLs: relayURLs.prefix(4).map(\.absoluteString)))))
    }
    guard registered else { return false }
    contacts[index] = updated
    guard persist() else { throw PlatformError.Unavailable }
    return true
  }
}
