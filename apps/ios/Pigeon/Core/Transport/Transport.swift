import Foundation

/// The link a message left on, shown in its details. Pigeon sends only over
/// relays; the other cases are in history that earlier versions saved.
enum TransportChannel: Codable, Equatable, Hashable {
  case bluetooth
  case localWiFi
  case relay(host: String)
}

/// Tells a durable transport whether it may delete an inbound message. A retry
/// disposition deliberately leaves the relay copy intact so a clean process can
/// resume from the last sealed ratchet state.
enum TransportMessageDisposition: Equatable {
  case consumed
  case retryAfterRestart
}
