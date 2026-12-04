import Foundation

nonisolated final class TransportGate: @unchecked Sendable {
  private let lock = NSLock()
  private var enabled: Bool

  init(enabled: Bool) {
    self.enabled = enabled
  }

  var isEnabled: Bool {
    lock.withLock { enabled }
  }

  func setEnabled(_ enabled: Bool) {
    lock.withLock { self.enabled = enabled }
  }

  @discardableResult
  func performIfEnabled(_ action: () -> Void) -> Bool {
    lock.withLock {
      guard enabled else { return false }
      action()
      return true
    }
  }
}

enum TransportStatus: String {
  case idle = "Idle"
  case unauthorized = "Bluetooth not authorized"
  case poweredOff = "Bluetooth is off"
  case scanning = "Scanning for peers…"
}

/// The link a message arrived over. It comes from which transport delivered the
/// bytes, never from the wire, so it adds no unauthenticated routing metadata.
enum TransportChannel: Codable, Equatable, Hashable {
  case bluetooth
  case localWiFi
  case relay(host: String)

  init(peerID: String) {
    let relayPrefix = "relay:"
    let wifiPrefix = "wifi:"
    if peerID.hasPrefix(relayPrefix) {
      self = .relay(host: String(peerID.dropFirst(relayPrefix.count)))
    } else if peerID.hasPrefix(wifiPrefix) {
      self = .localWiFi
    } else {
      self = .bluetooth
    }
  }
}

enum TransportKind: CaseIterable {
  case bluetooth
  case localWiFi
  case relay

  static var all: Set<TransportKind> { Set(allCases) }

  static var local: Set<TransportKind> { [.bluetooth, .localWiFi] }
}

/// A peer-to-peer byte pipe. It carries opaque ciphertext and knows nothing about
/// encryption, mesh envelopes, or identity. Implementations handle their own
/// discovery, connection management, and fragmentation; callers see only whole
/// messages.
@MainActor
protocol Transport: AnyObject {

  /// The link this transport drives, or `nil` for an aggregate (e.g.
  /// `CompositeTransport`) that owns several. Used to honor a channel filter.
  var kind: TransportKind? { get }
  var status: TransportStatus { get }

  var connectedPeerCount: Int { get }

  /// Recent activity, newest last — diagnostic only.
  var log: [String] { get }

  /// Invoked with each fully reassembled inbound message and an opaque,
  /// transport-scoped identifier for its immediate sender. The mesh layer does
  /// not trust this id for routing or security; it only deduplicates and relays
  /// authenticated envelopes.
  var onMessage: ((_ message: Data, _ peerID: String) -> TransportMessageDisposition)? { get set }

  /// Fired when this transport's reachability *improves* — a peer connects and
  /// its channel is ready, or a relay authenticates — so the session layer can
  /// (re)drive establishment and flush pending messages on the event instead of
  /// polling on a timer. Coarse and best-effort: it may fire more than
  /// once per real change, so consumers must be idempotent. Never fired for a
  /// drop (nothing to send when a link goes away).
  var onConnectivity: (() -> Void)? { get set }

  /// Sends an opaque message. `recipient` is the intended destination's identity
  /// key when known (a direct, originated message), or `nil` for address-less
  /// flooding (e.g. relaying someone else's packet onward). It is only a
  /// delivery hint: flood transports like BLE ignore it and broadcast to all
  /// peers, while a point-to-point transport (the relay) uses it to address the
  /// recipient's mailbox and skips `nil` (it does not flood the internet).
  func broadcast(_ message: Data, to recipient: Data?)

  /// Sends restricted to `channels` (pass `TransportKind.all` for every link).
  /// Lets the session force a message onto a specific link, e.g. relay-only when
  /// a chat is switched off Bluetooth.
  func broadcast(_ message: Data, to recipient: Data?, over channels: Set<TransportKind>)

  /// User-initiated recovery nudge. Transports should restart discovery or
  /// reconnect their sockets without changing app/session state.
  func refreshConnections()

  /// Starts or stops this link. Disabling must stop discovery, disconnect live
  /// resources, and reject network activity until explicitly re-enabled.
  func setEnabled(_ enabled: Bool)
}

/// Tells a durable transport whether it may delete an inbound message. A retry
/// disposition deliberately leaves the relay copy intact so a clean process can
/// resume from the last sealed ratchet state.
enum TransportMessageDisposition: Equatable {
  case consumed
  case retryAfterRestart
}

extension Transport {
  var kind: TransportKind? { nil }

  func broadcast(_ message: Data, to recipient: Data?, over channels: Set<TransportKind>) {
    if let kind, !channels.contains(kind) { return }
    broadcast(message, to: recipient)
  }

  func refreshConnections() {}

  func setEnabled(_: Bool) {}
}
