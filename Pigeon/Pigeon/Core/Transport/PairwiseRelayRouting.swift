import Foundation
import PigeonFFI

extension PairwiseRelayTransport {
  /// Each relay's deposits, in the order the core queued them. An item goes
  /// to every relay on its recipient's latest card, so one relay being down
  /// does not hold it; the first relay to store it retires it. An item for a
  /// mailbox no card names keeps the relay the core chose. `cardRelays`
  /// returns the relays on the latest card of the contact with a member id,
  /// or none for a member id that is not a contact.
  static func deposits(
    for snapshot: PigeonCoreSnapshot, cardRelays: (Data) -> [URL]
  ) -> [URL: [PairwiseRelayEffect]] {
    let advertised = advertisedRelays(snapshot.pairwiseContacts, cardRelays: cardRelays)
    var deposits: [URL: [PairwiseRelayEffect]] = [:]
    for item in snapshot.pendingOutbound where !item.localOnly {
      guard let effect = effect(item) else { continue }
      var relays = advertised[item.destination] ?? []
      if relays.isEmpty, let named = URL(string: item.relayURL), isRelayEndpoint(named) {
        relays = [named]
      }
      for relay in relays {
        deposits[relay, default: []].append(effect)
      }
    }
    return deposits
  }

  /// The relays on each contact's latest card, keyed by the mailbox the core
  /// delivers that contact's chat objects to. Before the chat opens that is
  /// the mailbox on the card, which nothing has authenticated yet, so a card
  /// that claims a mailbox an opened chat owns, or that a second unopened
  /// card also claims, is left out and cannot redirect that mailbox's mail.
  private static func advertisedRelays(
    _ contacts: [PigeonPairwiseContactState], cardRelays: (Data) -> [URL]
  ) -> [Data: [URL]] {
    var authenticated: [Data: [URL]] = [:]
    var claimed: [Data: [URL]] = [:]
    var contested: Set<Data> = []
    for state in contacts where state.mailboxAddress.count == 32 {
      let relays = unique(cardRelays(state.memberID).filter(isRelayEndpoint))
      if !state.identity.isEmpty {
        authenticated[state.mailboxAddress] = relays
      } else if claimed.updateValue(relays, forKey: state.mailboxAddress) != nil {
        contested.insert(state.mailboxAddress)
      }
    }
    for (address, relays) in claimed
    where !contested.contains(address) && authenticated[address] == nil {
      authenticated[address] = relays
    }
    return authenticated
  }

  private static func effect(_ item: PigeonCoreOutboundItem) -> PairwiseRelayEffect? {
    guard item.kind == .pairwise, item.destination.count == 32, !item.payload.isEmpty else {
      return nil
    }
    return PairwiseRelayEffect(id: item.id, recipient: item.destination, payload: item.payload)
  }

  private static func isRelayEndpoint(_ relay: URL) -> Bool {
    guard let scheme = relay.scheme?.lowercased() else { return false }
    return (scheme == "ws" || scheme == "wss") && relay.host?.isEmpty == false
  }

  private static func unique(_ relays: [URL]) -> [URL] {
    var seen: Set<URL> = []
    return relays.filter { seen.insert($0).inserted }
  }
}
