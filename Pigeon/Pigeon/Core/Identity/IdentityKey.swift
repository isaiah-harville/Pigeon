import CryptoKit
import Foundation

struct IdentityPublicKey: Equatable, Sendable {
  let signingKey: Curve25519.Signing.PublicKey

  var rawRepresentation: Data { signingKey.rawRepresentation }

  init(signingKey: Curve25519.Signing.PublicKey) {
    self.signingKey = signingKey
  }

  init(rawRepresentation: Data) throws {
    self.signingKey = try Curve25519.Signing.PublicKey(rawRepresentation: rawRepresentation)
  }

  static func == (lhs: IdentityPublicKey, rhs: IdentityPublicKey) -> Bool {
    lhs.rawRepresentation == rhs.rawRepresentation
  }

  func isValidSignature(_ signature: Data, for data: Data) -> Bool {
    signingKey.isValidSignature(signature, for: data)
  }

  var fingerprintBytes: Data {
    Data(SHA256.hash(data: rawRepresentation))
  }

  /// A glance aid only. Full comparison must use the safety number.
  var shortFingerprint: String {
    let hex = fingerprintBytes.map { String(format: "%02X", $0) }
    let head = hex.prefix(4).joined()
    let tail = hex.suffix(4).joined()
    return "\(head)…\(tail)"
  }

  var fingerprint: String {
    let hex = fingerprintBytes.map { String(format: "%02X", $0) }.joined()
    return stride(from: 0, to: hex.count, by: 4).map { offset in
      let start = hex.index(hex.startIndex, offsetBy: offset)
      let end = hex.index(start, offsetBy: 4, limitedBy: hex.endIndex) ?? hex.endIndex
      return String(hex[start..<end])
    }.joined(separator: " ")
  }
}
