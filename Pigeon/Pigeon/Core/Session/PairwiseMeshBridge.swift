import Foundation
import PigeonFFI

enum PairwiseMeshBridge {
  /// Wraps the 1:1 items `pigeon_client::route` sends over nearby links:
  /// local-only items, and a KeyPackage or Welcome whose destination mailbox
  /// `opensChatLocally` says is reached locally.
  static func outboundEnvelopes(
    items: [PigeonCoreOutboundItem],
    sender: Data,
    sentItemIDs: inout Set<String>,
    opensChatLocally: (Data) -> Bool
  ) -> [SessionEnvelope] {
    sentItemIDs.formIntersection(Set(items.map(\.id)))
    var envelopes: [SessionEnvelope] = []
    for delivery in PigeonCoreOutboundItem.pairwiseDeliveries(items)
    where !sentItemIDs.contains(delivery.id) {
      switch delivery.links {
      case .nearbyOnly: break
      case .relayAndNearbyIfReachable where opensChatLocally(delivery.recipient): break
      case .relay, .relayAndNearbyIfReachable: continue
      }
      envelopes.append(
        SessionEnvelope(
          type: .pairwise, sender: sender, recipient: delivery.recipient,
          payload: delivery.payload))
      sentItemIDs.insert(delivery.id)
    }
    return envelopes
  }
}

extension SessionManager {
  func fanOutPairwiseMesh(snapshot: PigeonCoreSnapshot) {
    guard let sender = myMailboxAddress else { return }
    let envelopes = PairwiseMeshBridge.outboundEnvelopes(
      items: snapshot.pendingOutbound,
      sender: sender,
      sentItemIDs: &meshedPairwiseOutboundIDs
    ) { [self] mailbox in
      relay == nil
        || contacts.contains { $0.mailboxAddress == mailbox && usesBluetooth($0) }
    }
    for envelope in envelopes {
      mesh.send(envelope.encoded(), to: envelope.recipient, over: TransportKind.local)
    }
  }
}
