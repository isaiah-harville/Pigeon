import PigeonFFI
import XCTest

@testable import Pigeon

@MainActor
final class BluetoothFragmentBudgetTests: XCTestCase {

  private let headerBytes = Int(meshLimits().fragmentHeaderBytes)

  func testNoLivePathFallsBackToTheFloor() {
    XCTAssertEqual(
      PeerTransport.fragmentPayloadBudget(smallestNegotiatedLength: nil),
      BluetoothConstants.maxFragmentPayload)
  }

  func testSmallMtuIsClampedUpToTheFloor() {
    XCTAssertEqual(
      PeerTransport.fragmentPayloadBudget(smallestNegotiatedLength: 23),
      BluetoothConstants.maxFragmentPayload)
  }

  func testNegotiatedMtuRaisesThePayloadByTheHeader() {
    let budget = PeerTransport.fragmentPayloadBudget(smallestNegotiatedLength: 185)
    XCTAssertEqual(budget, 185 - headerBytes)
    XCTAssertGreaterThan(budget, BluetoothConstants.maxFragmentPayload)
  }

  func testGenerousMtuIsCappedAtTheCeiling() {
    XCTAssertEqual(
      PeerTransport.fragmentPayloadBudget(smallestNegotiatedLength: 512),
      BluetoothConstants.maxFragmentPayloadCeiling)
  }

  func testRealisticMtuFragmentsFitTheNegotiatedLength() {
    for length in [185, 247, 400, 512, 1000] {
      let budget = PeerTransport.fragmentPayloadBudget(smallestNegotiatedLength: length)
      XCTAssertLessThanOrEqual(budget + headerBytes, length)
      XCTAssertGreaterThanOrEqual(budget, BluetoothConstants.maxFragmentPayload)
    }
  }
}
