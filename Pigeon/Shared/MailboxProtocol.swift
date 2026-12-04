//  The relay mailbox protocol facts the app and the notification service
//  extension share. A mailbox address is the SHA-256 of a domain string and the
//  owner's ML-DSA-65 public key (pigeon-core `mailbox_address`); a subscriber
//  proves ownership with an `auth` frame carrying that full key and an ML-DSA-65
//  signature over the challenge transcript.

import Foundation

nonisolated enum MailboxProtocol {
  /// The relay's `/ws` mailbox protocol, used for pairwise and invite mailboxes.
  static let version = 5

  /// The largest frame the relay sends or accepts on a mailbox socket: one
  /// 256 KiB base64 ciphertext plus its envelope (`MAX_MAILBOX_FRAME_BYTES`).
  static let maximumFrameBytes = 256 * 1024 + 1024

  static let challengeDomain = Data("pigeon/mailbox-challenge/v1".utf8)

  /// The bytes an owner signs to answer the relay's challenge: pigeon-core's
  /// `mailbox_challenge_transcript`, which the relay verifies.
  static func challengeTranscript(nonce: Data) -> Data {
    challengeDomain + nonce
  }

  static func authFrame(publicKey: Data, signature: Data) -> [String: Any] {
    [
      "type": "auth",
      "public_key": publicKey.hexEncoded,
      "signature": signature.base64EncodedString(),
    ]
  }
}
