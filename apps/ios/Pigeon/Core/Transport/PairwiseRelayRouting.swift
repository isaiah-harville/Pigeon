import Foundation
import PigeonClientSDK
import PigeonFFI

extension PairwiseRelayTransport {
  /// Each relay's deposits, in the order the core queued them, as
  /// `pigeon_client::route` picks them for every client. An item goes to
  /// every relay on its recipient's latest card, so one relay being down does
  /// not hold it; the first relay to store it retires it. `cardRelays`
  /// returns the relays on the latest card of the contact with a member id,
  /// or none for a member id that is not a contact.
  static func deposits(
    for snapshot: PigeonCoreSnapshot, cardRelays: (Data) -> [URL]
  ) -> [URL: [PairwiseRelayEffect]] {
    let deliveries = PigeonCoreOutboundItem.pairwiseDeliveries(
      snapshot.pendingOutbound, contacts: snapshot.pairwiseContacts
    ) { cardRelays($0).map(\.absoluteString) }
    let deliveryByID = Dictionary(
      snapshot.pendingOutbound.map { ($0.id, $0.delivery) }
    ) { first, _ in first }
    var deposits: [URL: [PairwiseRelayEffect]] = [:]
    for delivery in deliveries {
      let effect = PairwiseRelayEffect(
        id: delivery.id, recipient: delivery.recipient, payload: delivery.payload,
        delivery: deliveryByID[delivery.id] ?? .unspecified)
      for relay in delivery.relays.compactMap(URL.init(string:)) {
        deposits[relay, default: []].append(effect)
      }
    }
    return deposits
  }
}
