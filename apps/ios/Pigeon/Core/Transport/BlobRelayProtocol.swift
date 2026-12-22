import Foundation
import PigeonClientSDK
import PigeonFFI

/// Blob protocol 1 on a relay's `/blob/ws`: text frames are JSON, and a
/// blob's bytes travel in the binary frame right after `put_*` or `blob`.
/// The golden frames are in `proto/relay/blob-v1/`.
enum BlobRelayProtocol {
  nonisolated static let version = 1
  nonisolated static let maximumTextFrameBytes = 16 * 1024
  nonisolated private static let identifierBytes = 32

  enum Reply: Equatable, Sendable {
    case compatible(version: Int)
    case incompatible(minimum: Int, maximum: Int)
    case stored(locator: Data)
    case blob(locator: Data, size: Int)
    case missing(locator: Data)
    case error(locator: Data?, reason: String)
  }

  /// `/blob/ws` on a relay URL's host, keeping its `ws` or `wss` scheme as
  /// pointers and cards allow. `nil` for another scheme, credentials, or a
  /// fragment. Matches `pigeon-client`'s endpoint rule.
  nonisolated static func endpoint(for relayURL: String) -> URL? {
    guard !relayURL.contains(where: \.isWhitespace),
      var components = URLComponents(string: relayURL),
      let scheme = components.scheme?.lowercased(), scheme == "ws" || scheme == "wss",
      components.host?.isEmpty == false,
      components.user == nil, components.password == nil, components.fragment == nil
    else { return nil }
    components.scheme = scheme
    components.path = "/blob/ws"
    components.query = nil
    return components.url
  }

  /// The URL a pointer names for blobs stored on a group relay, which may be
  /// an `https://` URL in group state.
  static func pointerRelayURL(forGroupRelay relayURL: URL) -> String? {
    GroupRelayEndpoint.url(for: relayURL, path: "")?.absoluteString
  }

  nonisolated static func hello() throws -> Data {
    try encode([
      "type": "hello", "min_protocol_version": version, "max_protocol_version": version,
    ])
  }

  nonisolated static func putMailbox(locator: Data, recipient: Data, size: Int) throws -> Data {
    try requireIdentifier(locator)
    try requireIdentifier(recipient)
    return try encode([
      "type": "put_mailbox", "locator": locator.hexEncoded, "recipient": recipient.hexEncoded,
      "size": size,
    ])
  }

  nonisolated static func putGroup(
    locator: Data, authorization: BlobPutAuthorizationView, readers: UInt32, size: Int
  ) throws -> Data {
    try requireIdentifier(locator)
    try requireIdentifier(authorization.coordinationId)
    try requireIdentifier(authorization.capabilityId)
    return try encode([
      "type": "put_group", "locator": locator.hexEncoded,
      "coordination_id": authorization.coordinationId.hexEncoded,
      "capability_id": authorization.capabilityId.hexEncoded, "readers": readers,
      "signature": authorization.signature.base64EncodedString(), "size": size,
    ])
  }

  nonisolated static func get(locator: Data) throws -> Data {
    try requireIdentifier(locator)
    return try encode(["type": "get", "locator": locator.hexEncoded])
  }

  nonisolated static func parse(_ frame: Data) throws -> Reply {
    guard frame.count <= maximumTextFrameBytes,
      let object = try? JSONSerialization.jsonObject(with: frame) as? [String: Any]
    else { throw RelayError.protocolError }
    switch object["type"] as? String {
    case "compatible":
      return .compatible(version: try integer(object["protocol_version"]))
    case "incompatible":
      return .incompatible(
        minimum: try integer(object["min_protocol_version"]),
        maximum: try integer(object["max_protocol_version"]))
    case "stored":
      return .stored(locator: try identifier(object["locator"]))
    case "blob":
      return .blob(locator: try identifier(object["locator"]), size: try integer(object["size"]))
    case "missing":
      return .missing(locator: try identifier(object["locator"]))
    case "error":
      guard let reason = object["reason"] as? String else { throw RelayError.protocolError }
      let locator = try object["locator"].map(identifier)
      return .error(locator: locator, reason: reason)
    default:
      throw RelayError.protocolError
    }
  }

  nonisolated private static func requireIdentifier(_ value: Data) throws {
    guard value.count == identifierBytes else { throw RelayError.protocolError }
  }

  nonisolated private static func identifier(_ value: Any?) throws -> Data {
    guard let hex = value as? String, hex.count == identifierBytes * 2,
      let bytes = Data(hexString: hex)
    else { throw RelayError.protocolError }
    return bytes
  }

  nonisolated private static func integer(_ value: Any?) throws -> Int {
    guard let number = value as? NSNumber, CFGetTypeID(number) != CFBooleanGetTypeID(),
      let integer = Int(number.stringValue), integer >= 0
    else { throw RelayError.protocolError }
    return integer
  }

  nonisolated private static func encode(_ object: [String: Any]) throws -> Data {
    guard JSONSerialization.isValidJSONObject(object) else { throw RelayError.protocolError }
    return try JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])
  }
}

extension Data {
  /// Lowercase or uppercase hex, two digits a byte; `nil` for anything else.
  nonisolated init?(hexString: String) {
    let digits = Array(hexString.utf8)
    guard digits.count.isMultiple(of: 2) else { return nil }
    var bytes = [UInt8]()
    bytes.reserveCapacity(digits.count / 2)
    var index = 0
    while index < digits.count {
      guard let high = Self.nibble(digits[index]), let low = Self.nibble(digits[index + 1]) else {
        return nil
      }
      bytes.append(high << 4 | low)
      index += 2
    }
    self.init(bytes)
  }

  nonisolated private static func nibble(_ digit: UInt8) -> UInt8? {
    switch digit {
    case 0x30...0x39: digit - 0x30
    case 0x61...0x66: digit - 0x61 + 10
    case 0x41...0x46: digit - 0x41 + 10
    default: nil
    }
  }
}
