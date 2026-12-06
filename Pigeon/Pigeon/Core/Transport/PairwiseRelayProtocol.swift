import Foundation
import PigeonFFI

enum PairwiseRelayProtocol {
  enum ServerFrame: Equatable {
    case published(requestID: String?)
    case refused(requestID: String?)
    case ignored
  }

  static func publish(
    sender: Data, recipient: Data, payload: Data, requestID: String?,
    delivery: MailboxProtocol.Delivery?
  ) throws -> Data {
    try encode(
      publishFrame(
        sender: sender, recipient: recipient, payload: payload, requestID: requestID,
        delivery: delivery))
  }

  static func publishFrame(
    sender: Data, recipient: Data, payload: Data, requestID: String?,
    delivery: MailboxProtocol.Delivery?
  ) throws -> [String: Any] {
    guard sender.count == 32, recipient.count == 32, !payload.isEmpty else {
      throw RelayError.protocolError
    }
    let envelope = SessionEnvelope(
      type: .pairwise, sender: sender, recipient: recipient, payload: payload)
    // The relay receiver enters through MeshService; a one-hop packet keeps it
    // from flooding this addressed delivery onto nearby links.
    let packet = MeshPacket(
      packetId: MeshPacket.randomID(), ttl: 1, payload: envelope.encoded())
    return MailboxProtocol.publishFrame(
      recipient: recipient, ciphertext: packet.encoded(), requestID: requestID,
      delivery: delivery)
  }

  static func hello() throws -> Data {
    try encode(MailboxProtocol.helloFrame())
  }

  static func classify(_ object: [String: Any]) -> ServerFrame {
    switch object["type"] as? String {
    case "published":
      guard let id = object["id"] as? String, !id.isEmpty else { return .ignored }
      return .published(requestID: requestID(object))
    case "error":
      return .refused(requestID: requestID(object))
    default:
      return .ignored
    }
  }

  private static func requestID(_ object: [String: Any]) -> String? {
    guard let id = object["request_id"] as? String, !id.isEmpty else { return nil }
    return id
  }

  private static func encode(_ object: [String: Any]) throws -> Data {
    guard JSONSerialization.isValidJSONObject(object) else { throw RelayError.protocolError }
    return try JSONSerialization.data(withJSONObject: object)
  }
}
