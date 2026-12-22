import Foundation
import XCTest

@testable import Pigeon

final class TypingAndReceiptPacingTests: XCTestCase {
  private let start = Date(timeIntervalSince1970: 1_800_000_000)

  func testTypingIsAnnouncedAtMostEveryTenSecondsWhileKeysArePressed() {
    var signal = TypingSignal()
    let announced = stride(from: 0.0, through: 25, by: 1).filter {
      signal.keystroke(at: start.addingTimeInterval($0))
    }

    XCTAssertEqual(announced, [0, 10, 20])
  }

  func testStoppedGoesOutAfterFiveIdleSecondsAndOnlyOnce() {
    var signal = TypingSignal()
    _ = signal.keystroke(at: start)
    _ = signal.keystroke(at: start.addingTimeInterval(3))

    XCTAssertFalse(signal.stopIfIdle(at: start.addingTimeInterval(7.9)))
    XCTAssertTrue(signal.stopIfIdle(at: start.addingTimeInterval(8)))
    XCTAssertFalse(signal.stopIfIdle(at: start.addingTimeInterval(20)))
    XCTAssertFalse(signal.stop())
  }

  func testSendingStopsTypingAndTheNextKeystrokeAnnouncesAgain() {
    var signal = TypingSignal()
    _ = signal.keystroke(at: start)

    XCTAssertTrue(signal.stop())
    XCTAssertTrue(signal.keystroke(at: start.addingTimeInterval(1)))
  }

  func testAnIndicatorHidesFifteenSecondsAfterTheLastTyping() {
    let bob = Data([2])
    var indicators = TypingIndicators()
    indicators.apply(true, from: bob, at: start)
    indicators.apply(true, from: bob, at: start.addingTimeInterval(10))

    XCTAssertEqual(indicators.typers(at: start.addingTimeInterval(24.9)), [bob])
    XCTAssertEqual(indicators.typers(at: start.addingTimeInterval(25)), [])
  }

  func testStoppedHidesTheIndicatorAtOnce() {
    let bob = Data([2])
    var indicators = TypingIndicators()
    indicators.apply(true, from: bob, at: start)
    indicators.apply(false, from: bob, at: start.addingTimeInterval(1))

    XCTAssertEqual(indicators.typers(at: start.addingTimeInterval(1)), [])
    XCTAssertTrue(indicators.isEmpty)
  }

  func testAReceiptGoesOutAtMostEveryTwoSecondsPerChat() {
    var batch = ReadReceiptBatch<String>()
    batch.add(["a"])
    XCTAssertEqual(batch.take(at: start, limit: 128), ["a"])

    batch.add(["b"])
    XCTAssertEqual(batch.take(at: start.addingTimeInterval(1.9), limit: 128), [])
    batch.add(["c", "b"])
    XCTAssertEqual(batch.dueAt, start.addingTimeInterval(2))
    XCTAssertEqual(batch.take(at: start.addingTimeInterval(2), limit: 128), ["b", "c"])
    XCTAssertNil(batch.dueAt)
  }

  func testAReceiptNamesAtMostOneHundredTwentyEightNewestMessages() {
    var batch = ReadReceiptBatch<Int>()
    batch.add(Array(0..<200))

    let taken = batch.take(at: start, limit: MessageChangeRule.maximumReadReceiptIDs)

    XCTAssertEqual(MessageChangeRule.maximumReadReceiptIDs, 128)
    XCTAssertEqual(taken, Array(72..<200))
    XCTAssertNil(batch.dueAt)
  }
}
