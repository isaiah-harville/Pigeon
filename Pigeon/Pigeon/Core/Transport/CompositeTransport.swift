import Foundation

@MainActor
final class CompositeTransport: Transport {
  private let transports: [any Transport]
  private var isEnabled = true

  init(_ transports: [any Transport]) {
    self.transports = transports
  }

  var onMessage: ((_ message: Data, _ peerID: String) -> TransportMessageDisposition)? {
    didSet { installCallbacks() }
  }

  var onConnectivity: (() -> Void)? {
    didSet { installCallbacks() }
  }

  func broadcast(_ message: Data, to recipient: Data?) {
    broadcast(message, to: recipient, over: TransportKind.all)
  }

  func broadcast(_ message: Data, to recipient: Data?, over channels: Set<TransportKind>) {
    guard isEnabled else { return }
    for transport in transports {
      transport.broadcast(message, to: recipient, over: channels)
    }
  }

  func refreshConnections() {
    guard isEnabled else { return }
    for transport in transports {
      transport.refreshConnections()
    }
  }

  func setEnabled(_ enabled: Bool) {
    guard isEnabled != enabled else { return }
    isEnabled = enabled
    for transport in transports {
      transport.setEnabled(enabled)
    }
  }

  var status: TransportStatus { transports.first?.status ?? .idle }

  var connectedPeerCount: Int {
    transports.reduce(0) { $0 + $1.connectedPeerCount }
  }

  var log: [String] { transports.flatMap(\.log) }

  private func installCallbacks() {
    for transport in transports {
      transport.onMessage = { [weak self] message, peerID in
        guard let self, self.isEnabled else { return .retryAfterRestart }
        return self.onMessage?(message, peerID) ?? .retryAfterRestart
      }
      transport.onConnectivity = { [weak self] in
        guard let self, self.isEnabled else { return }
        self.onConnectivity?()
      }
    }
  }
}
