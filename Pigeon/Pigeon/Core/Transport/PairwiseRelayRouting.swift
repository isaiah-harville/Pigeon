import Foundation
import PigeonFFI

extension PairwiseRelayTransport {
  /// Each relay's deposits, in the order the core queued them. `cardRelays`
  /// returns the relays on the latest card of the contact with a member id,
  /// or none for a member id that is not a contact.
  static func deposits(
    for snapshot: PigeonCoreSnapshot, cardRelays _: (Data) -> [URL]
  ) -> [URL: [PairwiseRelayEffect]] {
    var deposits: [URL: [PairwiseRelayEffect]] = [:]
    for item in snapshot.pendingOutbound where !item.localOnly {
      guard let effect = effect(item), let relay = relayEndpoint(item.relayURL) else { continue }
      deposits[relay, default: []].append(effect)
    }
    return deposits
  }

  private static func effect(_ item: PigeonCoreOutboundItem) -> PairwiseRelayEffect? {
    guard item.kind == .pairwise, item.destination.count == 32, !item.payload.isEmpty else {
      return nil
    }
    return PairwiseRelayEffect(id: item.id, recipient: item.destination, payload: item.payload)
  }

  private static func relayEndpoint(_ string: String) -> URL? {
    guard let relay = URL(string: string),
      let scheme = relay.scheme?.lowercased(),
      scheme == "ws" || scheme == "wss",
      relay.host?.isEmpty == false
    else { return nil }
    return relay
  }
}
