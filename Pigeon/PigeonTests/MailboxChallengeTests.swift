import CryptoKit
import XCTest

@testable import Pigeon

final class MailboxChallengeTests: XCTestCase {
  func testAnswerRefusesANonceThatIsNot32BytesAndSignsNothing() {
    for count in [0, 31, 33] {
      var signed: [Data] = []
      let answer = MailboxProtocol.answer(
        challenge: challenge(Data(repeating: 7, count: count)),
        publicKey: Data(repeating: 1, count: 4)
      ) { transcript in
        signed.append(transcript)
        return Data(repeating: 2, count: 4)
      }
      XCTAssertNil(answer, "a \(count)-byte nonce is refused")
      XCTAssertEqual(signed, [], "a \(count)-byte nonce is never signed")
    }
  }

  func testAnswerSignsTheDomainThenA32ByteNonce() throws {
    let nonce = Data(repeating: 7, count: 32)
    var signed: [Data] = []
    let answer = try XCTUnwrap(
      MailboxProtocol.answer(challenge: challenge(nonce), publicKey: Data([0xab])) { transcript in
        signed.append(transcript)
        return Data([0xcd])
      })
    XCTAssertEqual(signed, [Data("pigeon/mailbox-challenge/v1".utf8) + nonce])
    XCTAssertEqual(answer["type"] as? String, "auth")
    XCTAssertEqual(answer["public_key"] as? String, "ab")
    XCTAssertEqual(answer["signature"] as? String, Data([0xcd]).base64EncodedString())
  }

  func testAnswerRefusesAFrameThatIsNotAChallenge() {
    var frame = challenge(Data(repeating: 7, count: 32))
    frame["type"] = "ok"
    var signCount = 0
    XCTAssertNil(
      MailboxProtocol.answer(challenge: frame, publicKey: Data()) { _ in
        signCount += 1
        return Data()
      })
    XCTAssertEqual(signCount, 0)
  }

  /// The notification service extension answers with a throwing CryptoKit
  /// ML-DSA-65 signer over the same shared function.
  func testExtensionSignerAnswersOnlyA32ByteNonce() throws {
    let key = try MLDSA65.PrivateKey()
    let sign = { (transcript: Data) throws -> Data? in try key.signature(for: transcript) }
    for count in [0, 31, 33] {
      XCTAssertNil(
        try MailboxProtocol.answer(
          challenge: challenge(Data(repeating: 9, count: count)),
          publicKey: key.publicKey.rawRepresentation, sign: sign))
    }
    let nonce = Data(repeating: 9, count: 32)
    let answer = try XCTUnwrap(
      try MailboxProtocol.answer(
        challenge: challenge(nonce), publicKey: key.publicKey.rawRepresentation, sign: sign))
    let signature = try XCTUnwrap(
      Data(base64Encoded: try XCTUnwrap(answer["signature"] as? String)))
    XCTAssertTrue(
      key.publicKey.isValidSignature(
        signature, for: Data("pigeon/mailbox-challenge/v1".utf8) + nonce))
  }

  func testInviteInboxRefusesAChallengeNonceThatIsNot32Bytes() throws {
    for count in [0, 31, 33] {
      let frame = try JSONSerialization.data(
        withJSONObject: challenge(Data(repeating: 5, count: count)))
      XCTAssertThrowsError(try GroupInviteRelayProtocol.decode(frame))
    }
  }

  private func challenge(_ nonce: Data) -> [String: Any] {
    ["type": "challenge", "nonce": nonce.base64EncodedString()]
  }
}
