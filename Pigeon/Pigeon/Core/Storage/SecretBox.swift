import CryptoKit
import Foundation

nonisolated enum SecretBoxError: Error, Equatable {
  case sealFailed
  case openFailed
}

/// AES-256-GCM seal/open with a random nonce, suitable for encrypting many
/// records under one long-lived key. `authenticating` binds data that is not
/// encrypted, such as a segment's place in a file.
nonisolated enum SecretBox {

  static func seal(_ plaintext: Data, key: SymmetricKey) throws -> Data {
    try seal(plaintext, key: key, authenticating: Data())
  }

  static func open(_ box: Data, key: SymmetricKey) throws -> Data {
    try open(box, key: key, authenticating: Data())
  }

  static func seal(_ plaintext: Data, key: SymmetricKey, authenticating: Data) throws -> Data {
    let sealed = try AES.GCM.seal(plaintext, using: key, authenticating: authenticating)
    guard let combined = sealed.combined else { throw SecretBoxError.sealFailed }
    return combined
  }

  static func open(_ box: Data, key: SymmetricKey, authenticating: Data) throws -> Data {
    do {
      let sealedBox = try AES.GCM.SealedBox(combined: box)
      return try AES.GCM.open(sealedBox, using: key, authenticating: authenticating)
    } catch {
      throw SecretBoxError.openFailed
    }
  }
}
