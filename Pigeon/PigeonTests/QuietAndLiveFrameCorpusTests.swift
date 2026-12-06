import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

/// The frames mailbox protocol 6 and group relay protocol 10 add or change,
/// from `proto/relay/mailbox-v6` and `proto/relay/group-v10`.
@MainActor
final class QuietAndLiveFrameCorpusTests: XCTestCase {
  private typealias Corpus = RelayFrameCorpus
  private let recipient = Data(repeating: 0xcd, count: 32)

  func testTheAppSendsAndReadsEveryProtocol6And10Frame() throws {
    XCTAssertEqual(
      try Corpus.names("mailbox-v6"),
      [
        "client-hello", "client-publish-quiet", "client-publish-live", "server-compatible",
        "server-signal",
      ])
    XCTAssertEqual(
      try Corpus.names("group-v10"),
      [
        "client-hello", "client-append-quiet", "client-signal", "server-compatible",
        "server-signal",
      ]
    )
  }

  func testEveryMailboxHelloOffersProtocols5Through6() throws {
    let hello = try Corpus.object("mailbox-v6", "client-hello")
    XCTAssertEqual(try Corpus.object(frame: MailboxProtocol.helloFrame()), hello)
    XCTAssertEqual(try Corpus.object(encoded: PairwiseRelayProtocol.hello()), hello)
    XCTAssertEqual(try Corpus.object(encoded: GroupInviteRelayProtocol.hello()), hello)
    guard case .string(let text) = try RelayTransport.helloMessage() else {
      XCTFail("hello is a text frame")
      return
    }
    XCTAssertEqual(try Corpus.object(encoded: Data(text.utf8)), hello)
  }

  func testQuietAndLivePublishesEncodeToTheCorpus() throws {
    for (delivery, name) in [
      (MailboxProtocol.Delivery.quiet, "client-publish-quiet"),
      (.live, "client-publish-live"),
    ] {
      XCTAssertEqual(
        try Corpus.object(
          frame: MailboxProtocol.publishFrame(
            recipient: recipient, ciphertext: Corpus.ciphertext, requestID: Corpus.requestID,
            delivery: delivery)),
        try Corpus.object("mailbox-v6", name), name)

      let encoded = try PairwiseRelayProtocol.publish(
        sender: Data(repeating: 1, count: 32), recipient: recipient, payload: Data([9]),
        requestID: Corpus.requestID, delivery: delivery)
      var sent = try XCTUnwrap(JSONSerialization.jsonObject(with: encoded) as? [String: Any])
      sent["ciphertext"] = Corpus.ciphertext.base64EncodedString()
      XCTAssertEqual(try Corpus.object(frame: sent), try Corpus.object("mailbox-v6", name), name)
    }
  }

  func testMailboxServerFramesDecodeFromTheCorpus() throws {
    let compatible = try Corpus.dictionary("mailbox-v6", "server-compatible")
    XCTAssertEqual(
      RelayTransport.relayInfo(from: compatible),
      RelayTransport.RelayInfo(
        relayVersion: "1.2.3", minimumProtocolVersion: 5, maximumProtocolVersion: 6,
        selectedProtocolVersion: 6, compatibility: .compatible))
    XCTAssertEqual(
      try GroupInviteRelayProtocol.decode(Corpus.data("mailbox-v6", "server-compatible")),
      .compatible)
    XCTAssertEqual(
      RelayTransport.classifyInbound(try Corpus.dictionary("mailbox-v6", "server-signal")),
      .signal(Corpus.ciphertext))
  }

  func testGroupHelloOffersProtocols9Through10() throws {
    XCTAssertEqual(
      try Corpus.object(encoded: GroupRelayProtocol.hello()),
      try Corpus.object("group-v10", "client-hello"))
  }

  func testGroupItemsEncodeToTheCorpusOnAProtocol10Session() throws {
    let connection = GroupRelayConnection(group: GroupRelayFixture.group())
    connection.quietAndLive = true
    let transport = GroupRelayTransport(signer: { _, _ in Data() })
    for (delivery, name) in [
      (PigeonCoreOutboundDelivery.quiet, "client-append-quiet"), (.live, "client-signal"),
    ] {
      let effect = GroupRelayFixture.append("item", delivery: delivery)
      XCTAssertEqual(
        try Corpus.object(encoded: transport.data(for: .effect(effect), connection: connection)),
        try Corpus.object("group-v10", name), name)
    }
  }

  func testGroupServerFramesDecodeFromTheCorpus() throws {
    XCTAssertEqual(
      try GroupRelaySocket.decode(Corpus.data("group-v10", "server-compatible")),
      .compatible(protocolVersion: 10, relayVersion: "1.2.3"))
    XCTAssertEqual(
      try GroupRelaySocket.decode(Corpus.data("group-v10", "server-signal")),
      .signal(Corpus.ciphertext))
  }
}
