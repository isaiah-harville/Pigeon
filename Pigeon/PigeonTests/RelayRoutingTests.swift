import XCTest

@testable import Pigeon

@MainActor
final class RelayRoutingTests: XCTestCase {

  private func url(_ s: String) -> URL { URL(string: s)! }

  func testRelayInfoParsesCompatibleVersionMetadata() {
    let info = RelayTransport.relayInfo(from: [
      "type": "compatible",
      "protocol_version": 5,
      "relay_version": "0.4.0",
      "min_protocol_version": 5,
      "max_protocol_version": 5,
    ])

    XCTAssertEqual(
      info,
      .init(
        relayVersion: "0.4.0", minimumProtocolVersion: 5, maximumProtocolVersion: 5,
        selectedProtocolVersion: 5, compatibility: .compatible))
  }

  func testRelayInfoDirectsUpdateTowardOlderSide() {
    XCTAssertEqual(
      RelayTransport.relayInfo(from: [
        "type": "incompatible", "relay_version": "0.1.0",
        "min_protocol_version": 2, "max_protocol_version": 3,
      ])?.compatibility,
      .updateRelay)
    XCTAssertEqual(
      RelayTransport.relayInfo(from: [
        "type": "incompatible", "relay_version": "0.3.0",
        "min_protocol_version": 7, "max_protocol_version": 8,
      ])?.compatibility,
      .updateApp)
  }

  func testRelayInfoRejectsBooleanAndFractionalProtocolVersions() {
    XCTAssertNil(
      RelayTransport.relayInfo(from: [
        "type": "compatible", "protocol_version": true,
      ]))
    XCTAssertNil(
      RelayTransport.relayInfo(from: [
        "type": "incompatible", "min_protocol_version": 1.5,
        "max_protocol_version": 2,
      ]))
    XCTAssertNil(
      RelayTransport.relayInfo(from: [
        "type": "incompatible", "min_protocol_version": 1,
        "max_protocol_version": false,
      ]))
  }

  func testRelayProbeTimeoutCancelsAStalledOperation() async {
    let clock = ContinuousClock()
    let started = clock.now
    do {
      let _: String = try await RelayPinger.withTimeout(.milliseconds(20)) {
        try await Task.sleep(for: .seconds(10))
        return "late"
      }
      XCTFail("A silent relay must time out")
    } catch RelayError.timeout {
      XCTAssertLessThan(started.duration(to: clock.now), .seconds(1))
    } catch {
      XCTFail("Unexpected error: \(error)")
    }
  }

  func testOlderCompatibleRelayWithoutReleaseMetadataRemainsUsable() {
    XCTAssertEqual(
      RelayTransport.relayInfo(from: ["type": "compatible", "protocol_version": 5]),
      .init(
        relayVersion: nil, minimumProtocolVersion: nil, maximumProtocolVersion: nil,
        selectedProtocolVersion: 5, compatibility: .compatible))
  }

  func testAnonymousProbeUsesTextHelloFrameAcceptedByRelay() throws {
    switch try RelayTransport.helloMessage() {
    case .string(let text):
      let object = try XCTUnwrap(
        JSONSerialization.jsonObject(with: Data(text.utf8)) as? [String: Any])
      XCTAssertEqual(object["type"] as? String, "hello")
      XCTAssertEqual(object["min_protocol_version"] as? Int, 5)
      XCTAssertEqual(object["max_protocol_version"] as? Int, 6)
    case .data:
      XCTFail("The relay ignores binary WebSocket frames")
    @unknown default:
      XCTFail("Unsupported WebSocket message type")
    }
  }

  func testIncompatibleRelaysAreNotAdvertised() {
    let compatible = url("wss://compatible.example/ws")
    let incompatible = url("wss://old.example/ws")
    XCTAssertEqual(
      RelayTransport.advertisedRelays(
        configured: [compatible, incompatible], excluding: [incompatible]),
      [compatible])
  }

  func testReconfigureRetainsKnownIncompatibilityUntilRelayNegotiatesSuccessfully() {
    let incompatible = url("wss://old.example/ws")
    XCTAssertEqual(
      RelayTransport.retainedIncompatibleRelays(
        current: [incompatible], wanted: [incompatible]),
      [incompatible])
  }

  func testWantedConnectionsUnionsAndDeduplicatesPreservingOrder() {
    let mine = [url("wss://a.example/ws"), url("wss://b.example/ws")]
    let contacts = [url("wss://b.example/ws"), url("wss://c.example/ws")]
    XCTAssertEqual(
      RelayTransport.wantedConnections(myRelays: mine, contactRelays: contacts),
      [url("wss://a.example/ws"), url("wss://b.example/ws"), url("wss://c.example/ws")])
  }

  func testWantedConnectionsEmptyWhenNothingConfigured() {
    XCTAssertTrue(RelayTransport.wantedConnections(myRelays: [], contactRelays: []).isEmpty)
  }

  func testClassifyValidEnvelope() {
    let ciphertext = Data([1, 2, 3, 4])
    let frame = RelayTransport.classifyInbound([
      "type": "envelope", "id": "abc", "ciphertext": ciphertext.base64EncodedString(),
    ])
    XCTAssertEqual(frame, .envelope(.init(id: "abc", ciphertext: ciphertext)))
  }

  func testClassifyEnvelopeMissingFieldsIsIgnored() {
    XCTAssertEqual(RelayTransport.classifyInbound(["type": "envelope", "id": "abc"]), .ignored)
    XCTAssertEqual(
      RelayTransport.classifyInbound(["type": "envelope", "ciphertext": "AQID"]), .ignored)
  }

  func testClassifyEnvelopeWithNonBase64CiphertextIsIgnored() {
    let frame = RelayTransport.classifyInbound([
      "type": "envelope", "id": "abc", "ciphertext": "not base64!!",
    ])
    XCTAssertEqual(frame, .ignored)
  }

  func testPublishAnswersAndUnknownTypesAreIgnoredOnAMailboxSubscription() {
    XCTAssertEqual(
      RelayTransport.classifyInbound(["type": "error", "message": "boom"]), .ignored)
    XCTAssertEqual(
      RelayTransport.classifyInbound([
        "type": "published", "id": "server-id", "request_id": "request-1-1",
      ]),
      .ignored)
    XCTAssertEqual(RelayTransport.classifyInbound(["type": "wat"]), .ignored)
    XCTAssertEqual(RelayTransport.classifyInbound([:]), .ignored)
  }

  func testRelayAcknowledgesOnlyDurablyConsumedMessages() {
    XCTAssertTrue(RelayTransport.shouldAcknowledge(.consumed))
    XCTAssertFalse(RelayTransport.shouldAcknowledge(.retryAfterRestart))
  }
}
