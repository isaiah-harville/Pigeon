import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

final class PairwiseRelayProtocolTests: XCTestCase {
  func testPublishedPairwisePayloadCanPassThroughMeshReceiverAndNamesNoSender() throws {
    let recipient = Data(repeating: 2, count: 32)
    let payload = Data([3, 4, 5])

    let object = try XCTUnwrap(
      JSONSerialization.jsonObject(
        with: try PairwiseRelayProtocol.publish(
          recipient: recipient, payload: payload, requestID: nil, delivery: nil))
        as? [String: String])

    XCTAssertEqual(object["type"], "publish")
    XCTAssertEqual(object["recipient"], recipient.hexEncoded)
    let encodedCiphertext = try XCTUnwrap(object["ciphertext"])
    let ciphertext = try XCTUnwrap(Data(base64Encoded: encodedCiphertext))
    let packet = try MeshPacket(decoding: ciphertext)
    let reception = MeshRouter().ingest(packet)
    XCTAssertNil(reception.relay)
    let envelopeBytes = try XCTUnwrap(reception.deliver)
    XCTAssertEqual(envelopeBytes[2..<34], Data(count: 32))
    let envelope = try SessionEnvelope(decoding: envelopeBytes)
    XCTAssertEqual(envelope.type, EnvelopeType.pairwise)
    XCTAssertEqual(envelope.sender, Data(count: 32))
    XCTAssertEqual(envelope.recipient, recipient)
    XCTAssertEqual(envelope.payload, payload)
  }

  func testPublishRejectsMalformedRoutingFields() {
    XCTAssertThrowsError(
      try PairwiseRelayProtocol.publish(
        recipient: Data(repeating: 2, count: 31), payload: Data([3]), requestID: nil,
        delivery: nil))
    XCTAssertThrowsError(
      try PairwiseRelayProtocol.publish(
        recipient: Data(repeating: 2, count: 32), payload: Data(), requestID: nil, delivery: nil))
  }

  func testPublishedConfirmationIsStrictlyClassified() {
    XCTAssertEqual(
      PairwiseRelayProtocol.classify(["type": "published", "id": "42"]),
      .published(requestID: nil))
    XCTAssertEqual(
      PairwiseRelayProtocol.classify(["type": "published", "id": "42", "request_id": "a"]),
      .published(requestID: "a"))
    XCTAssertEqual(PairwiseRelayProtocol.classify(["type": "error"]), .refused(requestID: nil))
    XCTAssertEqual(
      PairwiseRelayProtocol.classify(["type": "error", "request_id": "b"]),
      .refused(requestID: "b"))
    XCTAssertEqual(PairwiseRelayProtocol.classify(["type": "future"]), .ignored)
    XCTAssertEqual(PairwiseRelayProtocol.classify(["type": "published"]), .ignored)
  }

  func testPublishCarriesTheRequestID() throws {
    let object = try XCTUnwrap(
      JSONSerialization.jsonObject(
        with: try PairwiseRelayProtocol.publish(
          recipient: Data(repeating: 2, count: 32), payload: Data([3]), requestID: "item-1",
          delivery: nil)) as? [String: String])
    XCTAssertEqual(object["request_id"], "item-1")
  }

  func testTheRequestIDIsTheRustClientsDigestOfWhatTheRelayStores() {
    let welcome = PairwiseRelayEffect(
      id: "pairwise-welcome:0123", recipient: Data(repeating: 7, count: 32),
      payload: Data([1, 2, 3]), delivery: .unspecified)
    let retry = PairwiseRelayEffect(
      id: "another-id", recipient: welcome.recipient, payload: welcome.payload,
      delivery: .unspecified)

    XCTAssertEqual(
      welcome.requestID, "3b490c5cc14023041cfe6b23ecb4e1204d2d2805a2d317fb0b4dc01a521bd479",
      "pigeon_client::route::relay_request_id gives the same id")
    XCTAssertEqual(retry.requestID, welcome.requestID)
    XCTAssertNotEqual(effect("a").requestID, effect("b").requestID)
  }

  func testDeliveryQueueRetriesUntilDurableCoreAcknowledgement() {
    let now = ContinuousClock.now
    let first = effect("first")
    let second = effect("second")
    var queue = PairwiseRelayDeliveryQueue()
    queue.reconcile([first, second])

    XCTAssertEqual(queue.next(now: now), first)
    XCTAssertEqual(queue.next(now: now), second)
    XCTAssertEqual(queue.inFlightID(requestID: first.requestID), "first")
    queue.retryInFlight()
    XCTAssertEqual(queue.next(now: now), first)
    XCTAssertEqual(queue.next(now: now), second)
    queue.confirm(id: "second")
    queue.confirm(id: "first")
    XCTAssertTrue(queue.isEmpty)
  }

  func testDeliveryQueuePipelinesUpToItsWindow() {
    let now = ContinuousClock.now
    let effects = (0..<(PairwiseRelayDeliveryQueue.window + 3)).map { effect("item-\($0)") }
    var queue = PairwiseRelayDeliveryQueue()
    queue.reconcile(effects)

    var sent: [PairwiseRelayEffect] = []
    while let next = queue.next(now: now) { sent.append(next) }
    XCTAssertEqual(sent, Array(effects.prefix(PairwiseRelayDeliveryQueue.window)))
    queue.confirm(id: "item-0")
    XCTAssertEqual(queue.next(now: now), effects[PairwiseRelayDeliveryQueue.window])
  }

  func testRefusedDepositDoesNotBlockLaterDeposits() {
    let now = ContinuousClock.now
    let refused = effect("refused")
    let later = effect("later")
    var queue = PairwiseRelayDeliveryQueue()
    queue.reconcile([refused, later])

    XCTAssertEqual(queue.next(now: now), refused)
    XCTAssertTrue(queue.refuse(requestID: refused.requestID, now: now))
    XCTAssertEqual(queue.next(now: now), later)
    queue.confirm(id: "later")
    XCTAssertNil(queue.next(now: now), "the refused deposit waits out its backoff")
    XCTAssertEqual(queue.next(now: now + .seconds(1)), refused)
    XCTAssertTrue(queue.refuse(requestID: refused.requestID, now: now + .seconds(1)))
    XCTAssertNil(queue.next(now: now + .seconds(2)), "a second refusal doubles the backoff")
    XCTAssertEqual(queue.next(now: now + .seconds(3)), refused)
    XCTAssertFalse(queue.refuse(requestID: "unknown", now: now))
  }

  func testReceiptWithoutRequestIDIsOnlyAcceptedForASingleDeposit() {
    let now = ContinuousClock.now
    var queue = PairwiseRelayDeliveryQueue()
    queue.reconcile([effect("a"), effect("b")])
    _ = queue.next(now: now)
    _ = queue.next(now: now)
    XCTAssertNil(queue.inFlightID(requestID: nil))
    XCTAssertEqual(queue.inFlightID(requestID: effect("a").requestID), "a")
    queue.confirm(id: "a")
    XCTAssertEqual(queue.inFlightID(requestID: nil), "b")
  }

  func testConfirmingAnItemTheCoreAlreadyDroppedKeepsTheRestInFlight() {
    let now = ContinuousClock.now
    var queue = PairwiseRelayDeliveryQueue()
    queue.reconcile([effect("a"), effect("b")])
    _ = queue.next(now: now)
    _ = queue.next(now: now)
    queue.reconcile([effect("b")])
    queue.confirm(id: "a")
    XCTAssertEqual(queue.inFlightID(requestID: effect("b").requestID), "b")
  }

  func testReconcileDropsItemsTheCoreNoLongerOwns() {
    let now = ContinuousClock.now
    var queue = PairwiseRelayDeliveryQueue()
    queue.reconcile([effect("a"), effect("b")])
    _ = queue.next(now: now)
    XCTAssertNotNil(queue.oldestInFlight)
    queue.reconcile([effect("b")])
    XCTAssertNil(queue.oldestInFlight)
    XCTAssertEqual(queue.next(now: now), effect("b"))
  }

  private func effect(_ id: String) -> PairwiseRelayEffect {
    PairwiseRelayEffect(
      id: id, recipient: Data(repeating: 1, count: 32), payload: Data(id.utf8),
      delivery: .unspecified)
  }
}
