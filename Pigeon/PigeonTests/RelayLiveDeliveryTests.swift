import CryptoKit
import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

/// Quiet and live items on the relay transports (ADR 0014): a quiet item is
/// stored without a push where the relay can, and a live item goes out once
/// on an open protocol 6 or 10 connection or is dropped, and the core takes
/// it as delivered either way.
@MainActor
final class RelayLiveDeliveryTests: XCTestCase {
  private let relay = URL(string: "wss://relay.example/ws")!
  private let mailbox = Data(repeating: 7, count: 32)

  func testEachDeliveryTravelsAsTheRustClientSendsIt() {
    let cases: [(PigeonCoreOutboundDelivery, RelayLink, RelayDelivery)] = [
      (.unspecified, .closed, .wait),
      (.quiet, .closed, .wait),
      (.live, .closed, .retire),
      (.unspecified, .open(quietAndLive: false), .store),
      (.quiet, .open(quietAndLive: false), .store),
      (.live, .open(quietAndLive: false), .retire),
      (.unspecified, .open(quietAndLive: true), .store),
      (.quiet, .open(quietAndLive: true), .storeQuietly),
      (.live, .open(quietAndLive: true), .live),
      (.unknown(9), .open(quietAndLive: true), .store),
      (.unknown(9), .closed, .wait),
    ]
    for (delivery, link, expected) in cases {
      XCTAssertEqual(RelayDelivery(delivery, over: link), expected, "\(delivery) over \(link)")
    }
  }

  func testPairwiseDepositsKeepEachItemsDelivery() {
    let deposits = PairwiseRelayTransport.deposits(
      for: snapshot([item("typing", .live), item("edit", .quiet), item("text", .unspecified)]),
      cardRelays: { _ in [] })

    XCTAssertEqual(deposits[relay]?.map(\.delivery), [.live, .quiet, .unspecified])
  }

  func testAPairwiseLiveItemWithNoOpenRelayIsAcknowledgedUnsent() {
    let transport = PairwiseRelayTransport(sender: Data(repeating: 1, count: 32))
    defer { transport.disconnect() }
    var delivered: [String] = []
    transport.onEffectDelivered = {
      delivered.append($0)
      return true
    }

    transport.reconfigure(snapshot: snapshot([item("text", .unspecified), item("typing", .live)]))

    XCTAssertEqual(delivered, ["typing"])
  }

  func testAPairwiseLiveItemRidesAnotherOpenConnectionToItsRelayOnce() throws {
    let transport = PairwiseRelayTransport(sender: Data(repeating: 1, count: 32))
    defer { transport.disconnect() }
    var published: [(URL, [String: Any])] = []
    transport.publishLiveElsewhere = {
      published.append(($0, $1))
      return true
    }
    var delivered: [String] = []
    transport.onEffectDelivered = {
      delivered.append($0)
      return false
    }
    let pending = snapshot([item("typing", .live)])

    transport.reconfigure(snapshot: pending)
    transport.reconfigure(snapshot: pending)

    XCTAssertEqual(published.map(\.0), [relay])
    let frame = try XCTUnwrap(published.first?.1)
    XCTAssertEqual(frame["type"] as? String, "publish")
    XCTAssertEqual(frame["delivery"] as? String, "live")
    XCTAssertEqual(frame["recipient"] as? String, mailbox.hexEncoded)
    XCTAssertEqual(frame["request_id"] as? String, "typing")
    XCTAssertEqual(delivered, ["typing", "typing"])
  }

  func testAPairwiseLiveItemTheCoreDidNotTakeIsAcknowledgedOnTheNextSnapshot() {
    let transport = PairwiseRelayTransport(sender: Data(repeating: 1, count: 32))
    defer { transport.disconnect() }
    var accepts = false
    var attempts: [String] = []
    transport.onEffectDelivered = {
      attempts.append($0)
      return accepts
    }
    let pending = snapshot([item("typing", .live)])

    transport.reconfigure(snapshot: pending)
    accepts = true
    transport.reconfigure(snapshot: pending)
    transport.reconfigure(snapshot: pending)

    XCTAssertEqual(attempts, ["typing", "typing"])
  }

  func testAGroupQuietItemIsAnOrdinaryAppendOnAProtocol9Session() throws {
    let connection = GroupRelayConnection(group: GroupRelayFixture.group())
    let transport = GroupRelayTransport(signer: { _, _ in Data() })

    XCTAssertEqual(
      try RelayFrameCorpus.object(
        encoded: transport.data(
          for: .effect(GroupRelayFixture.append("edit", delivery: .quiet)),
          connection: connection)),
      try RelayFrameCorpus.object("group-v9", "client-append"))
  }

  func testAGroupLiveItemOnAProtocol9SessionIsAcknowledgedUnsent() {
    let connection = GroupRelayConnection(group: GroupRelayFixture.group())
    let text = GroupRelayFixture.append("text")
    connection.queue = [
      .effect(GroupRelayFixture.append("typing", delivery: .live)), .effect(text),
    ]
    connection.fetchedAfterConnect = true
    let (transport, delivered) = recordingGroupTransport()

    XCTAssertEqual(connection.takeNext(), .effect(text))
    transport.sendNext(connection)

    XCTAssertEqual(delivered(), ["typing"])
  }

  func testAGroupLiveItemWithNoOpenSessionIsAcknowledgedUnsent() {
    let connection = GroupRelayConnection(group: GroupRelayFixture.group())
    connection.quietAndLive = true
    connection.queue = [.effect(GroupRelayFixture.append("typing", delivery: .live))]
    let (transport, delivered) = recordingGroupTransport()

    transport.sendNext(connection)

    XCTAssertEqual(delivered(), ["typing"])
    XCTAssertTrue(connection.queue.isEmpty)
  }

  func testAGroupLiveItemIsSentAsASignalAndAcknowledgedOnItsOK() throws {
    let connection = GroupRelayConnection(group: GroupRelayFixture.group())
    connection.quietAndLive = true
    connection.fetchedAfterConnect = true
    let typing = GroupRelayFixture.append("typing", delivery: .live)
    connection.queue = [.effect(typing)]
    let (transport, delivered) = recordingGroupTransport()

    let operation = try XCTUnwrap(connection.takeNext())
    XCTAssertEqual(operation, .effect(typing))
    XCTAssertEqual(
      try RelayFrameCorpus.object(encoded: transport.data(for: operation, connection: connection)),
      try RelayFrameCorpus.object("group-v10", "client-signal"))
    connection.awaiting = operation
    try transport.handle(.ok, for: connection)

    XCTAssertEqual(delivered(), ["typing"])
    XCTAssertNil(connection.awaiting)
  }

  func testAGroupLiveItemTheRelayRefusesIsAcknowledgedAndKeepsTheSession() throws {
    let connection = GroupRelayConnection(group: GroupRelayFixture.group())
    connection.awaiting = .effect(GroupRelayFixture.append("typing", delivery: .live))
    let (transport, delivered) = recordingGroupTransport()

    XCTAssertNoThrow(try transport.handle(.error("signal rate exceeded"), for: connection))
    XCTAssertEqual(delivered(), ["typing"])

    connection.awaiting = .advance(4)
    XCTAssertThrowsError(try transport.handle(.error("unauthorized"), for: connection))
  }

  func testAGroupSignalReachesTheCoreAndMovesNoCursor() throws {
    let connection = GroupRelayConnection(group: GroupRelayFixture.group())
    connection.awaiting = .fetchMessages
    let transport = GroupRelayTransport(signer: { _, _ in Data() })
    var received: [(Data, String)] = []
    transport.onMessage = {
      received.append(($0, $1))
      return .retry
    }
    let ciphertext = Data([1, 2, 3])

    XCTAssertNoThrow(try transport.handle(.signal(ciphertext), for: connection))

    XCTAssertEqual(received.map(\.0), [ciphertext])
    let digest = Data(SHA256.hash(data: GroupRelayFixture.coordinationID + ciphertext))
    XCTAssertEqual(received.map(\.1), ["relay-group-signal-\(digest.hexEncoded)"])
    XCTAssertLessThanOrEqual(
      received[0].1.utf8.count, SessionManager.maximumCoreCommandIDBytes,
      "the core refuses a request id longer than 128 bytes")
    XCTAssertEqual(connection.awaiting, .fetchMessages)
    XCTAssertTrue(connection.queue.isEmpty)
  }

  func testGroupHandshakesSkipSignalsAndWakes() async {
    let nonce = Data(repeating: 9, count: 32)
    var frames: [GroupRelayProtocol.ServerFrame] = [
      .signal(Data([1])), .wake, .challenge(nonce), .signal(Data([2])), .ok,
    ]
    let next = { frames.removeFirst() }

    let challenge = await GroupRelaySocket.handshakeFrame(next)
    let answer = await GroupRelaySocket.handshakeFrame(next)
    XCTAssertEqual(challenge, .challenge(nonce))
    XCTAssertEqual(answer, .ok)
  }

  func testMailboxHandshakesSkipSignals() async {
    var frames: [[String: Any]] = [
      ["type": "signal", "ciphertext": "AQID"], ["type": "challenge"],
      ["type": "signal", "ciphertext": "AQID"],
    ]
    let next = { () -> [String: Any]? in frames.isEmpty ? nil : frames.removeFirst() }

    let challenge = await MailboxProtocol.handshakeFrame(next)
    let exhausted = await MailboxProtocol.handshakeFrame(next)
    XCTAssertEqual(challenge?["type"] as? String, "challenge")
    XCTAssertNil(exhausted)
  }

  func testAMailboxSignalCarriesNoEnvelopeIDToAcknowledge() {
    XCTAssertEqual(
      RelayTransport.classifyInbound(["type": "signal", "ciphertext": "AQID"]),
      .signal(Data([1, 2, 3])))
    XCTAssertEqual(RelayTransport.classifyInbound(["type": "signal", "ciphertext": ""]), .ignored)
  }

  private func recordingGroupTransport() -> (GroupRelayTransport, () -> [String]) {
    let transport = GroupRelayTransport(signer: { _, _ in Data() })
    var delivered: [String] = []
    transport.onEffectDelivered = {
      delivered.append($0)
      return true
    }
    return (transport, { delivered })
  }

  private func snapshot(_ items: [PigeonCoreOutboundItem]) -> PigeonCoreSnapshot {
    PigeonCoreSnapshot(
      checkpointGeneration: 1, groups: [], pendingOutbound: items, pairwiseContacts: [])
  }

  private func item(
    _ id: String, _ delivery: PigeonCoreOutboundDelivery
  ) -> PigeonCoreOutboundItem {
    PigeonCoreOutboundItem(
      id: id, kind: .pairwise, relayURL: relay.absoluteString, destination: mailbox,
      payload: Data([1]), delivery: delivery)
  }
}
