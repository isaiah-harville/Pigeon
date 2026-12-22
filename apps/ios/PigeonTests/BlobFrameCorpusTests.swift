import Foundation
import PigeonClientSDK
import PigeonFFI
import XCTest

@testable import Pigeon

/// Blob protocol 1 against the golden frames in `proto/relay/blob-v1/`, the
/// same files the relay and `pigeon-client` test against.
final class BlobFrameCorpusTests: XCTestCase {
  private typealias Corpus = RelayFrameCorpus
  private let locator = Data(repeating: 0x3c, count: 32)
  private let recipient = Data(repeating: 0xcd, count: 32)
  private let size = 1_048_592

  private func assertEncodes(_ frame: Data, as name: String, line: UInt = #line) throws {
    XCTAssertEqual(
      try Corpus.object(encoded: frame), try Corpus.object("blob-v1", name), name, line: line)
  }

  private func parse(_ name: String) throws -> BlobRelayProtocol.Reply {
    try BlobRelayProtocol.parse(Corpus.data("blob-v1", name))
  }

  func testClientFramesMatchTheCorpus() throws {
    try assertEncodes(BlobRelayProtocol.hello(), as: "client-hello")
    try assertEncodes(BlobRelayProtocol.get(locator: locator), as: "client-get")
    try assertEncodes(
      BlobRelayProtocol.putMailbox(locator: locator, recipient: recipient, size: size),
      as: "client-put_mailbox")
    let authorization = BlobPutAuthorizationView(
      coordinationId: Data((0..<32).map(UInt8.init)),
      capabilityId: Data(repeating: 0x06, count: 32),
      signature: Data(repeating: 0x08, count: pigeonSignatureBytes))
    try assertEncodes(
      BlobRelayProtocol.putGroup(
        locator: locator, authorization: authorization, readers: 3, size: size),
      as: "client-put_group")
  }

  func testServerFramesParseFromTheCorpus() throws {
    XCTAssertEqual(try parse("server-compatible"), .compatible(version: 1))
    XCTAssertEqual(try parse("server-incompatible"), .incompatible(minimum: 2, maximum: 3))
    XCTAssertEqual(try parse("server-stored"), .stored(locator: locator))
    XCTAssertEqual(try parse("server-blob"), .blob(locator: locator, size: size))
    XCTAssertEqual(try parse("server-missing"), .missing(locator: locator))
    XCTAssertEqual(
      try parse("server-error"), .error(locator: locator, reason: "at_capacity"))
  }

  func testEveryCorpusFrameIsCovered() throws {
    XCTAssertEqual(
      try Corpus.names("blob-v1"),
      [
        "client-get", "client-hello", "client-put_group", "client-put_mailbox", "server-blob",
        "server-compatible", "server-error", "server-incompatible", "server-missing",
        "server-stored",
      ])
  }

  func testMalformedRepliesAreProtocolErrors() {
    for frame in [
      #"{"type":"stored","locator":"3c3c"}"#,
      #"{"type":"blob","locator":"\#(String(repeating: "3c", count: 32))","size":-1}"#,
      #"{"type":"missing","locator":"\#(String(repeating: "zz", count: 32))"}"#,
      #"{"type":"error"}"#,
      #"{"type":"surprise"}"#,
      "not json",
    ] {
      XCTAssertThrowsError(try BlobRelayProtocol.parse(Data(frame.utf8)), frame)
    }
  }

  func testWrongLengthIdentifiersAreNotEncoded() {
    XCTAssertThrowsError(try BlobRelayProtocol.get(locator: Data(count: 31)))
    XCTAssertThrowsError(
      try BlobRelayProtocol.putMailbox(locator: locator, recipient: Data(count: 3), size: 1))
  }

  func testTheBlobEndpointIsOnTheRelaysHost() {
    XCTAssertEqual(
      BlobRelayProtocol.endpoint(for: "wss://relay.example:8443/ws")?.absoluteString,
      "wss://relay.example:8443/blob/ws")
    XCTAssertEqual(
      BlobRelayProtocol.endpoint(for: "WS://127.0.0.1:9000")?.absoluteString,
      "ws://127.0.0.1:9000/blob/ws")
    for refused in [
      "https://relay.example/ws", "wss://user@relay.example/ws", "wss:///ws",
      "wss://relay.example/ws#x", "wss://relay example/ws", "relay.example",
    ] {
      XCTAssertNil(BlobRelayProtocol.endpoint(for: refused), refused)
    }
  }

  func testAGroupRelayPointerUsesItsTLSWebSocketURL() throws {
    XCTAssertEqual(
      BlobRelayProtocol.pointerRelayURL(
        forGroupRelay: try XCTUnwrap(URL(string: "https://relay.example/group"))),
      "wss://relay.example")
  }
}
