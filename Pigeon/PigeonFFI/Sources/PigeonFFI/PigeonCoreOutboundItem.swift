import Foundation

public struct PigeonCoreOutboundItem: Equatable, Sendable {
  public let id: String
  public let kind: PigeonCoreOutboundKind
  public let relayURL: String
  public let destination: Data
  public let payload: Data
  public let localOnly: Bool
  public let delivery: PigeonCoreOutboundDelivery

  public init(
    id: String, kind: PigeonCoreOutboundKind, relayURL: String,
    destination: Data, payload: Data, localOnly: Bool = false,
    delivery: PigeonCoreOutboundDelivery = .unspecified
  ) {
    self.id = id
    self.kind = kind
    self.relayURL = relayURL
    self.destination = destination
    self.payload = payload
    self.localOnly = localOnly
    self.delivery = delivery
  }
}

/// What a relay may do with an outbound item.
public enum PigeonCoreOutboundDelivery: Equatable, Sendable {
  /// Stored, and the relay may wake the recipient with a push.
  case unspecified
  /// Stored, but never a push: edits, deletes, and read receipts.
  case quiet
  /// Never stored: typing. Only open relay connections and nearby links get it.
  case live
  case unknown(Int)
}
