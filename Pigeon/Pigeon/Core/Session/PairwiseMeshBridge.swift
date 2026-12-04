import Foundation
import PigeonFFI

enum PairwiseMeshBridge {
  /// Wraps local-only chat effects for the mesh. The core addresses a
  /// KeyPackage or Welcome to the relay, so one also goes over the mesh when
  /// `opensChatLocally` says its destination mailbox is reached locally.
  static func outboundEnvelopes(
    items: [PigeonCoreOutboundItem],
    sender: Data,
    sentItemIDs: inout Set<String>,
    opensChatLocally: (Data) -> Bool
  ) -> [SessionEnvelope] {
    sentItemIDs.formIntersection(Set(items.map(\.id)))
    var envelopes: [SessionEnvelope] = []
    for item in items
    where item.kind == .pairwise
      && (item.localOnly || (item.opensPairwiseChat && opensChatLocally(item.destination)))
      && !sentItemIDs.contains(item.id)
      && !item.payload.isEmpty
    {
      envelopes.append(
        SessionEnvelope(
          type: .pairwise, sender: sender, recipient: item.destination,
          payload: item.payload))
      sentItemIDs.insert(item.id)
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
