import Foundation
import XCTest

@testable import Pigeon

final class LockedInboxTests: XCTestCase {

  private func entry(_ byte: UInt8) -> Data { Data([byte]) }

  func testNotifiesOnlyOnFirstBufferUntilReset() {
    var inbox = LockedInbox()
    XCTAssertTrue(inbox.buffer(entry(1)), "first deposit should notify")
    XCTAssertFalse(inbox.buffer(entry(2)), "subsequent deposits coalesce")
    XCTAssertFalse(inbox.buffer(entry(3)))

    inbox.reset()
    XCTAssertTrue(inbox.buffer(entry(4)), "reset re-arms the notification")
  }

  func testDrainReturnsBufferedInOrderAndClears() {
    var inbox = LockedInbox()
    _ = inbox.buffer(entry(1))
    _ = inbox.buffer(entry(2))

    let drained = inbox.drain()
    XCTAssertEqual(drained, [entry(1), entry(2)])
    XCTAssertTrue(inbox.isEmpty)
    XCTAssertTrue(inbox.drain().isEmpty, "draining again yields nothing")
  }

  func testFloodIsBoundedToTheMostRecentEntries() {
    var inbox = LockedInbox()
    for index in 0..<600 { _ = inbox.buffer(Data([UInt8(index % 256)])) }

    let drained = inbox.drain()
    XCTAssertEqual(drained.count, 256, "buffer is capped at the flood bound")
    XCTAssertEqual(drained.last, Data([87]))
  }
}
