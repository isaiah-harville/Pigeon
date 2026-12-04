import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

@MainActor
final class MailboxFrameCorpusTests: XCTestCase {
  private typealias Corpus = RelayFrameCorpus
  private let mailbox = Data(repeating: 0xab, count: 32)
  private let recipient = Data(repeating: 0xcd, count: 32)
  private let publicKey = Data(repeating: 0x07, count: pigeonSigningPublicKeyBytes)
  private let signature = Data(repeating: 0x08, count: pigeonSignatureBytes)

  private func corpus(_ name: String) throws -> NSDictionary {
    try Corpus.object("mailbox-v5", name)
  }

  private func frame(_ name: String) throws -> Data {
    try Corpus.data("mailbox-v5", name)
  }

  func testTheAppSendsAndReadsEveryMailboxFrame() throws {
    let covered: Set<String> = [
      "client-hello", "client-publish", "client-invite_publish", "client-subscribe",
      "client-invite_subscribe", "client-auth", "client-ack", "client-register_push",
      "client-unregister_push", "server-compatible", "server-incompatible", "server-challenge",
      "server-envelope", "server-published", "server-ok", "server-error",
    ]
    XCTAssertEqual(try Corpus.names("mailbox-v5"), covered)
  }

  func testHelloEncodesToTheCorpus() throws {
    let hello = try corpus("client-hello")
    XCTAssertEqual(try Corpus.object(frame: MailboxProtocol.helloFrame()), hello)
    XCTAssertEqual(try Corpus.object(encoded: PairwiseRelayProtocol.hello()), hello)
    XCTAssertEqual(try Corpus.object(encoded: GroupInviteRelayProtocol.hello()), hello)
    guard case .string(let text) = try RelayTransport.helloMessage() else {
      XCTFail("hello is a text frame")
      return
    }
    XCTAssertEqual(try Corpus.object(encoded: Data(text.utf8)), hello)
  }

  func testClientFramesEncodeToTheCorpus() throws {
    XCTAssertEqual(
      try Corpus.object(
        frame: MailboxProtocol.publishFrame(
          recipient: recipient, ciphertext: Corpus.ciphertext, requestID: Corpus.requestID)),
      try corpus("client-publish"))
    XCTAssertEqual(
      try Corpus.object(
        encoded: GroupInviteRelayProtocol.publish(
          GroupInviteRelayTransport.Outbound(
            id: Corpus.requestID, relayURL: try XCTUnwrap(URL(string: "wss://relay.example")),
            destination: recipient, ciphertext: Corpus.ciphertext))),
      try corpus("client-invite_publish"))

    XCTAssertEqual(
      try Corpus.object(frame: MailboxProtocol.subscribeFrame(mailboxHex: mailbox.hexEncoded)),
      try corpus("client-subscribe"))
    XCTAssertEqual(
      try Corpus.object(encoded: GroupInviteRelayProtocol.subscribe(mailbox)),
      try corpus("client-invite_subscribe"))

    let auth = try corpus("client-auth")
    XCTAssertEqual(
      try Corpus.object(
        frame: MailboxProtocol.authFrame(publicKey: publicKey, signature: signature)), auth)
    XCTAssertEqual(
      try Corpus.object(
        encoded: GroupInviteRelayProtocol.auth(publicKey: publicKey, signature: signature)),
      auth)

    let ack = try corpus("client-ack")
    XCTAssertEqual(try Corpus.object(frame: MailboxProtocol.ackFrame(id: Corpus.envelopeID)), ack)
    XCTAssertEqual(try Corpus.object(encoded: GroupInviteRelayProtocol.ack(Corpus.envelopeID)), ack)

    XCTAssertEqual(
      try Corpus.object(frame: MailboxProtocol.registerPushFrame(token: Corpus.pushToken)),
      try corpus("client-register_push"))
    XCTAssertEqual(
      try Corpus.object(frame: MailboxProtocol.unregisterPushFrame(token: Corpus.pushToken)),
      try corpus("client-unregister_push"))
  }

  func testPairwisePublishCarriesTheCorpusFieldsAroundItsMeshPacket() throws {
    let encoded = try PairwiseRelayProtocol.publish(
      sender: Data(repeating: 1, count: 32), recipient: recipient, payload: Data([9]),
      requestID: Corpus.requestID)
    var sent = try XCTUnwrap(
      JSONSerialization.jsonObject(with: encoded) as? [String: Any])
    let packet = try XCTUnwrap(sent["ciphertext"] as? String)
    XCTAssertNotNil(Data(base64Encoded: packet))
    sent["ciphertext"] = Corpus.ciphertext.base64EncodedString()
    XCTAssertEqual(try Corpus.object(frame: sent), try corpus("client-publish"))
  }

  func testTheCorpusChallengeIsAnsweredWithTheCorpusAuth() throws {
    let answer = try MailboxProtocol.answer(
      challenge: Corpus.dictionary("mailbox-v5", "server-challenge"), publicKey: publicKey
    ) { transcript in
      XCTAssertEqual(transcript, MailboxProtocol.challengeDomain + Corpus.nonce)
      return signature
    }
    XCTAssertEqual(try Corpus.object(frame: try XCTUnwrap(answer)), try corpus("client-auth"))
  }

  func testServerFramesDecodeFromTheCorpus() throws {
    XCTAssertEqual(
      RelayTransport.relayInfo(from: try Corpus.dictionary("mailbox-v5", "server-compatible")),
      RelayTransport.RelayInfo(
        relayVersion: "1.2.3", minimumProtocolVersion: 5, maximumProtocolVersion: 5,
        selectedProtocolVersion: 5, compatibility: .compatible))
    XCTAssertEqual(
      RelayTransport.relayInfo(from: try Corpus.dictionary("mailbox-v5", "server-incompatible")),
      RelayTransport.RelayInfo(
        relayVersion: "1.2.3", minimumProtocolVersion: 6, maximumProtocolVersion: 7,
        selectedProtocolVersion: nil, compatibility: .updateApp))
    XCTAssertEqual(
      try GroupInviteRelayProtocol.decode(frame("server-compatible")), .compatible)
    XCTAssertEqual(
      try GroupInviteRelayProtocol.decode(frame("server-challenge")),
      .challenge(try XCTUnwrap(MailboxChallengeNonce(Corpus.nonce))))
    XCTAssertEqual(try GroupInviteRelayProtocol.decode(frame("server-ok")), .ok)

    let envelope = try Corpus.dictionary("mailbox-v5", "server-envelope")
    XCTAssertEqual(
      RelayTransport.classifyInbound(envelope),
      .envelope(.init(id: Corpus.envelopeID, ciphertext: Corpus.ciphertext)))
    XCTAssertEqual(
      try GroupInviteRelayProtocol.decode(frame("server-envelope")),
      .envelope(id: Corpus.envelopeID, ciphertext: Corpus.ciphertext))

    let published = try Corpus.dictionary("mailbox-v5", "server-published")
    XCTAssertEqual(
      PairwiseRelayProtocol.classify(published), .published(requestID: Corpus.requestID))
    XCTAssertEqual(
      RelayTransport.classifyInbound(published), .published(requestID: Corpus.requestID))
    XCTAssertEqual(
      try GroupInviteRelayProtocol.decode(frame("server-published")),
      .published(requestID: Corpus.requestID))

    let error = try Corpus.dictionary("mailbox-v5", "server-error")
    XCTAssertEqual(PairwiseRelayProtocol.classify(error), .refused(requestID: Corpus.requestID))
    XCTAssertEqual(
      RelayTransport.classifyInbound(error),
      .error(message: "rate limited", requestID: Corpus.requestID))
    XCTAssertEqual(
      try GroupInviteRelayProtocol.decode(frame("server-error")),
      .error(requestID: Corpus.requestID))
  }
}
