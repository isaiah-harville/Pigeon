import Foundation
import XCTest

@testable import Pigeon

final class DroppedRelaysTests: XCTestCase {
  private let old = URL(string: "wss://old.relay.example/ws")!
  private let kept = URL(string: "wss://kept.relay.example/ws")!
  private let new = URL(string: "wss://new.relay.example/ws")!
  private let start = Date(timeIntervalSince1970: 1_000_000)

  func testARemovedRelayIsReadUntilEveryContactAcknowledgesTheMove() {
    var dropped = DroppedRelays()
    dropped.change(from: [old, kept], to: [kept, new], now: start)
    XCTAssertEqual(dropped.reading(now: start), [old])
    XCTAssertFalse(dropped.drained(old, now: start), "contacts were not told yet")

    dropped.announced(["update-a", "update-b"])
    XCTAssertTrue(dropped.delivered("update-a"))
    XCTAssertFalse(dropped.drained(old, now: start), "one contact still owes a receipt")
    XCTAssertFalse(dropped.delivered("an-ordinary-message"))
    XCTAssertTrue(dropped.delivered("update-b"))

    XCTAssertTrue(dropped.drained(old, now: start))
    XCTAssertEqual(dropped.reading(now: start), [])
  }

  func testADroppedRelayIsReadForAtMostTheRelaysEnvelopeLifetime() {
    var dropped = DroppedRelays()
    dropped.change(from: [old], to: [new], now: start)
    let expired = start + DroppedRelays.lifetime

    XCTAssertEqual(dropped.reading(now: expired - 1), [old])
    XCTAssertEqual(dropped.reading(now: expired), [])
    XCTAssertTrue(dropped.drained(old, now: expired))
  }

  func testADrainedRelayStillHoldsAttachmentsUntilTheyExpire() throws {
    var dropped = DroppedRelays()
    dropped.change(from: [old], to: [new], now: start)
    dropped.announced([])
    XCTAssertTrue(dropped.drained(old, now: start + 10))
    dropped = try JSONDecoder().decode(DroppedRelays.self, from: JSONEncoder().encode(dropped))

    XCTAssertEqual(dropped.reading(now: start + 10), [])
    XCTAssertEqual(dropped.holdingAttachments(now: start + 10), [old])
    let expired = start + 2 * DroppedRelays.lifetime
    XCTAssertEqual(dropped.holdingAttachments(now: expired), [])
    dropped.change(from: [new], to: [new], now: expired)
    XCTAssertEqual(dropped, DroppedRelays(), "an expired relay is forgotten")
  }

  func testRelaysStoredByAnEarlierBuildStillLoad() throws {
    let stored = Data(
      """
      {"relays":[{"url":"wss://old.relay.example/ws","droppedAt":0,"announced":true,\
      "awaiting":[]}]}
      """.utf8)
    XCTAssertEqual(
      try JSONDecoder().decode(DroppedRelays.self, from: stored).relays.map(\.url), [old])
  }

  func testAddingADroppedRelayBackStopsTreatingItAsDropped() {
    var dropped = DroppedRelays()
    dropped.change(from: [old], to: [new], now: start)
    dropped.change(from: [new], to: [new, old], now: start + 10)

    XCTAssertEqual(dropped.reading(now: start + 10), [])
    XCTAssertTrue(dropped.drained(old, now: start + 10), "a listed relay is not drained")
  }

  func testALaterMoveWaitsForReceiptsOfTheNewestCard() {
    var dropped = DroppedRelays()
    dropped.change(from: [old], to: [kept], now: start)
    dropped.announced(["first-card"])
    dropped.change(from: [kept], to: [new], now: start + 10)
    dropped.announced(["second-card"])

    XCTAssertFalse(dropped.delivered("first-card"), "the older card no longer counts")
    XCTAssertEqual(dropped.reading(now: start + 10), [old, kept])
    XCTAssertTrue(dropped.delivered("second-card"))
    XCTAssertTrue(dropped.drained(old, now: start + 10))
    XCTAssertTrue(dropped.drained(kept, now: start + 10))
  }

  func testARelayThatIsNotDroppedIsNotRead() {
    var dropped = DroppedRelays()
    XCTAssertTrue(dropped.drained(old, now: start))
  }

  func testDroppedRelaysSurviveEncoding() throws {
    var dropped = DroppedRelays()
    dropped.change(from: [old], to: [new], now: start)
    dropped.announced(["update"])

    let decoded = try JSONDecoder().decode(
      DroppedRelays.self, from: try JSONEncoder().encode(dropped))

    XCTAssertEqual(decoded, dropped)
  }

  func testAnUnacknowledgedEnvelopeKeepsARelayFromLookingEmpty() {
    let now = ContinuousClock.now
    let quietSince = now - RelayTransport.drainQuiet

    XCTAssertTrue(RelayTransport.looksEmpty(lastEnvelope: quietSince, unacknowledged: 0, now: now))
    XCTAssertFalse(
      RelayTransport.looksEmpty(lastEnvelope: quietSince, unacknowledged: 1, now: now),
      "the relay still holds an envelope this device could not consume")
    XCTAssertFalse(
      RelayTransport.looksEmpty(lastEnvelope: now - .seconds(1), unacknowledged: 0, now: now),
      "the backlog may still be arriving")
  }
}
