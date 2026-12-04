import CryptoKit
import Foundation

enum SecretBoxError: Error, Equatable {
  case sealFailed
  case openFailed
}

/// AES-256-GCM seal/open with a random nonce, suitable for encrypting many
/// records under one long-lived key.
enum SecretBox {

  static func seal(_ plaintext: Data, key: SymmetricKey) throws -> Data {
    let sealed = try AES.GCM.seal(plaintext, using: key)
    guard let combined = sealed.combined else { throw SecretBoxError.sealFailed }
    return combined
  }

  static func open(_ box: Data, key: SymmetricKey) throws -> Data {
    do {
      let sealedBox = try AES.GCM.SealedBox(combined: box)
      return try AES.GCM.open(sealedBox, using: key)
    } catch {
      throw SecretBoxError.openFailed
    }
  }
}
