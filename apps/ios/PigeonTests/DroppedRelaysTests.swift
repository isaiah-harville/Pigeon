import Foundation
import XCTest

@testable import Pigeon

final class DroppedRelaysTests: XCTestCase {
  private let start = Date(timeIntervalSinceReferenceDate: 0)

  private func stored(_ extra: String = "") throws -> DroppedRelays {
    try JSONDecoder().decode(
      DroppedRelays.self,
      from: Data(
        """
        {"relays":[{"url":"wss://old.relay.example/ws","droppedAt":0,"announced":true,\
        "awaiting":[]\(extra)}]}
        """.utf8))
  }

  func testARelayAnEarlierVersionDroppedIsReadForAtMostTheRelaysEnvelopeLifetime() throws {
    let dropped = try stored()
    let expired = start + DroppedRelays.lifetime
    XCTAssertEqual(
      dropped.reading(now: expired - 1).map(\.absoluteString), ["wss://old.relay.example/ws"])
    XCTAssertEqual(dropped.reading(now: expired), [])
  }

  func testADrainedRelayIsNotReadAgain() throws {
    let dropped = try stored(",\"drainedAt\":5")
    XCTAssertEqual(dropped.reading(now: start + 10), [])
    XCTAssertEqual(dropped.relays.count, 1)
  }
}
