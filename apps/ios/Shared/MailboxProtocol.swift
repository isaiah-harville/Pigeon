//  The relay mailbox protocol facts the app and the notification service
//  extension share. A mailbox address is the SHA-256 of a domain string and the
//  owner's ML-DSA-65 public key (pigeon-core `mailbox_address`); a subscriber
//  proves ownership with an `auth` frame carrying that full key and an ML-DSA-65
//  signature over the challenge transcript.

import Foundation

nonisolated enum MailboxProtocol {
  /// The relay's `/ws` mailbox protocols, used for pairwise and invite
  /// mailboxes. Protocol 6 adds quiet and live publishes and `signal` frames.
  static let minimumVersion = 5
  static let version = 6
  static let versions = minimumVersion...version

  /// A publish's `delivery` on protocol 6: `quiet` is stored without a push,
  /// and `live` reaches the recipient's open connections as a `signal` and is
  /// never stored.
  enum Delivery: String {
    case quiet
    case live
  }

  /// The largest frame the relay sends or accepts on a mailbox socket: one
  /// 256 KiB base64 ciphertext plus its envelope (`MAX_MAILBOX_FRAME_BYTES`).
  static let maximumFrameBytes = 256 * 1024 + 1024

  static let challengeDomain = Data("pigeon/mailbox-challenge/v1".utf8)

  /// The bytes an owner signs to answer the relay's challenge: pigeon-core's
  /// `mailbox_challenge_transcript`, which the relay verifies.
  static func challengeTranscript(nonce: MailboxChallengeNonce) -> Data {
    challengeDomain + nonce.bytes
  }

  /// The `auth` frame answering a relay's `challenge` frame, or `nil` without
  /// calling `sign` when the frame is not a challenge with a 32-byte nonce.
  static func answer(
    challenge frame: [String: Any], publicKey: Data, sign: (Data) throws -> Data?
  ) rethrows -> [String: Any]? {
    guard frame["type"] as? String == "challenge",
      let text = frame["nonce"] as? String,
      let nonce = MailboxChallengeNonce(base64: text),
      let signature = try sign(challengeTranscript(nonce: nonce))
    else { return nil }
    return authFrame(publicKey: publicKey, signature: signature)
  }

  static func helloFrame() -> [String: Any] {
    ["type": "hello", "min_protocol_version": minimumVersion, "max_protocol_version": version]
  }

  static func subscribeFrame(mailboxHex: String) -> [String: Any] {
    ["type": "subscribe", "mailbox": mailboxHex]
  }

  static func authFrame(publicKey: Data, signature: Data) -> [String: Any] {
    [
      "type": "auth",
      "public_key": publicKey.hexEncoded,
      "signature": signature.base64EncodedString(),
    ]
  }

  static func publishFrame(
    recipient: Data, ciphertext: Data, requestID: String?, delivery: Delivery?
  ) -> [String: Any] {
    var frame: [String: Any] = [
      "type": "publish",
      "recipient": recipient.hexEncoded,
      "ciphertext": ciphertext.base64EncodedString(),
    ]
    if let requestID { frame["request_id"] = requestID }
    if let delivery { frame["delivery"] = delivery.rawValue }
    return frame
  }

  /// The next frame from `receive` that is not a `signal`, or `nil` once it
  /// returns none. The relay can hand a subscription a signal before its
  /// `ok`, and a signal is never stored, so skipping it loses nothing.
  static func handshakeFrame(
    _ receive: () async throws -> [String: Any]?
  ) async rethrows -> [String: Any]? {
    while let frame = try await receive() {
      if frame["type"] as? String != "signal" { return frame }
    }
    return nil
  }

  static func ackFrame(id: String) -> [String: Any] {
    ["type": "ack", "id": id]
  }

  static func registerPushFrame(token: String) -> [String: Any] {
    ["type": "register_push", "token": token]
  }

  static func unregisterPushFrame(token: String) -> [String: Any] {
    ["type": "unregister_push", "token": token]
  }

  /// The `detail` of the relay's `ok` answer to every authenticated
  /// `unregister_push`; it confirms the removal.
  static let pushUnregisteredDetail = "push unregistered"
}

/// A relay's mailbox challenge nonce: exactly 32 bytes, like pigeon-core's
/// `[u8; 32]`, so a relay cannot choose the length of what the owner signs.
nonisolated struct MailboxChallengeNonce: Equatable, Sendable {
  static let byteCount = 32

  let bytes: Data

  init?(_ bytes: Data) {
    guard bytes.count == Self.byteCount else { return nil }
    self.bytes = bytes
  }

  init?(base64 text: String) {
    guard let bytes = Data(base64Encoded: text) else { return nil }
    self.init(bytes)
  }
}
