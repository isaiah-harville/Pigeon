import Foundation
import PigeonClientSDK

/// A version 4 contact card: the QR or link payload that names its owner by
/// member id. It is unsigned, so every field is a hint until the owner's root
/// key arrives in the chat and the core checks it hashes to `memberID`.
public struct PigeonContactCard: Equatable, Sendable {
  /// The protobuf encoding, as transported in the QR code and persisted.
  public let encoded: Data
  /// SHA-384 member id of the owner's ML-DSA-65 root key (48 bytes).
  public let memberID: Data
  /// The owner's 32-byte relay mailbox address.
  public let mailboxAddress: Data
  public let name: String
  public let relayURLs: [String]

  /// Decodes a card. A card from before post-quantum Pigeon throws
  /// `PigeonError.LegacyContactCard`.
  public init(decoding data: Data) throws {
    let view = try parseContactCard(encoded: data)
    self.encoded = Data(data)
    self.memberID = view.memberId
    self.mailboxAddress = view.mailboxAddress
    self.name = view.name
    self.relayURLs = view.relayUrls
  }

  /// This device's own card for its ML-DSA-65 root public key.
  public init(rootPublicKey: Data, name: String, relayURLs: [String]) throws {
    try self.init(
      decoding: encodeContactCard(
        rootPublicKey: rootPublicKey, name: name, relayUrls: relayURLs))
  }
}
