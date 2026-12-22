import XCTest

@testable import Pigeon

final class ScanGateTests: XCTestCase {
  func testAHeldCodeCountsOnceAndTheScannerKeepsWorking() {
    var gate = ScanGate()
    let start = ContinuousClock.now

    XCTAssertTrue(gate.admits("bad", at: start))
    XCTAssertFalse(gate.admits("bad", at: start + .seconds(1)))
    XCTAssertFalse(gate.admits("bad", at: start + .seconds(2)), "still held up")
    XCTAssertTrue(gate.admits("good", at: start + .seconds(3)), "a bad code does not end scanning")
    XCTAssertTrue(gate.admits("bad", at: start + .seconds(4)))
    XCTAssertTrue(gate.admits("bad", at: start + .seconds(7)), "shown again after a pause")
  }
}
