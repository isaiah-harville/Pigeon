import Foundation
import PigeonFFI

enum GroupInviteRelayProtocol {
  static let version = MailboxProtocol.version
  static let maximumFrameBytes = MailboxProtocol.maximumFrameBytes

  enum Frame: Equatable {
    case compatible
    case challenge(MailboxChallengeNonce)
    case ok
    case published(requestID: String)
    case envelope(id: String, ciphertext: Data)
    case error(requestID: String?)
  }

  static func hello() throws -> Data {
    try encode([
      "type": "hello", "min_protocol_version": version,
      "max_protocol_version": version,
    ])
  }

  static func publish(_ effect: GroupInviteRelayTransport.Outbound) throws -> Data {
    guard effect.destination.count == 32, UUID(uuidString: effect.id) != nil,
      !effect.ciphertext.isEmpty
    else { throw RelayError.protocolError }
    return try encode([
      "type": "invite_publish", "recipient": effect.destination.hexEncoded,
      "ciphertext": effect.ciphertext.base64EncodedString(), "request_id": effect.id,
    ])
  }

  static func subscribe(_ address: Data) throws -> Data {
    guard address.count == 32 else { throw RelayError.protocolError }
    return try encode(["type": "invite_subscribe", "mailbox": address.hexEncoded])
  }

  static func auth(publicKey: Data, signature: Data) throws -> Data {
    guard publicKey.count == pigeonSigningPublicKeyBytes,
      signature.count == pigeonSignatureBytes
    else { throw RelayError.protocolError }
    return try encode(MailboxProtocol.authFrame(publicKey: publicKey, signature: signature))
  }

  static func ack(_ id: String) throws -> Data {
    guard isEnvelopeID(id) else { throw RelayError.protocolError }
    return try encode(["type": "ack", "id": id])
  }

  static func decode(_ data: Data) throws -> Frame {
    let object = try RelaySocket.object(from: data, maximumBytes: maximumFrameBytes)
    guard let type = object["type"] as? String else { throw RelayError.protocolError }
    switch type {
    case "compatible":
      guard object["protocol_version"] as? Int == version else { break }
      return .compatible
    case "challenge":
      guard let value = object["nonce"] as? String,
        let nonce = MailboxChallengeNonce(base64: value)
      else { break }
      return .challenge(nonce)
    case "ok":
      return .ok
    case "published":
      guard let id = object["id"] as? String, isEnvelopeID(id),
        let requestID = object["request_id"] as? String,
        UUID(uuidString: requestID) != nil
      else { break }
      return .published(requestID: requestID)
    case "envelope":
      guard let id = object["id"] as? String, isEnvelopeID(id),
        let value = object["ciphertext"] as? String,
        let ciphertext = Data(base64Encoded: value), !ciphertext.isEmpty
      else { break }
      return .envelope(id: id, ciphertext: ciphertext)
    case "error":
      return .error(requestID: object["request_id"] as? String)
    default:
      break
    }
    throw RelayError.protocolError
  }

  private static func isEnvelopeID(_ id: String) -> Bool {
    id.utf8.count == 32
      && id.utf8.allSatisfy { byte in
        (48...57).contains(byte) || (97...102).contains(byte)
      }
  }

  private static func encode(_ object: [String: Any]) throws -> Data {
    try JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])
  }
}
