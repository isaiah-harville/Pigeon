import Foundation

/// The link a message left on, shown in its details. Pigeon sends only over
/// relays; the other cases are in history that earlier versions saved.
nonisolated enum TransportChannel: Codable, Equatable, Hashable {
  case bluetooth
  case localWiFi
  case relay(host: String)
}
