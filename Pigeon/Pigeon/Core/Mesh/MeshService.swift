import Foundation
import PigeonFFI

@MainActor
@Observable
final class MeshService {

  private let transport: any Transport
  private let router = MeshRouter()

  /// Redelivered until the consumer reports durable consumption.
  var onMessage: ((Data, TransportChannel) -> TransportMessageDisposition)?

  var onConnectivity: (() -> Void)?

  var status: TransportStatus { transport.status }
  var connectedPeerCount: Int { transport.connectedPeerCount }
  var log: [String] { transport.log }

  convenience init() {
    self.init(transport: PeerTransport())
  }

  init(transport: any Transport) {
    self.transport = transport
    transport.onMessage = { [weak self] data, peerID in
      self?.handleInbound(data, channel: TransportChannel(peerID: peerID))
        ?? .retryAfterRestart
    }
    transport.onConnectivity = { [weak self] in self?.onConnectivity?() }
  }

  func send(_ message: Data, to recipient: Data?, over channels: Set<TransportKind>) {
    let packet = router.originate(message)
    transport.broadcast(packet.encoded(), to: recipient, over: channels)
  }

  func refreshConnections() {
    transport.refreshConnections()
  }

  func setConnectivityEnabled(_ enabled: Bool) {
    transport.setEnabled(enabled)
  }

  /// Feeds one envelope the notification service extension spooled from a
  /// relay through the same path as live relay delivery, so packet dedup and
  /// the core's idempotent commands absorb any copy that also arrived live.
  func receiveSpooled(_ data: Data) -> TransportMessageDisposition {
    handleInbound(data, channel: .relay(host: "spool"))
  }

  private func handleInbound(_ data: Data, channel: TransportChannel)
    -> TransportMessageDisposition
  {
    guard let packet = try? MeshPacket(decoding: data) else { return .consumed }
    let reception = router.ingest(packet)
    let disposition: TransportMessageDisposition
    if let payload = reception.deliver {
      disposition = onMessage?(payload, channel) ?? .retryAfterRestart
      router.setDeliveryRetryable(
        packetId: packet.packetId,
        retryable: disposition == .retryAfterRestart)
    } else {
      disposition = .consumed
    }
    // Address-less flooding, bounded by the seen-cache and TTL. The internet
    // relay ignores it and carries only directly addressed messages.
    if let relay = reception.relay {
      transport.broadcast(relay.encoded(), to: nil)
    }
    return disposition
  }
}
