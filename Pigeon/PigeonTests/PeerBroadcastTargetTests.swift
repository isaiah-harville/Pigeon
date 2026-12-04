import XCTest

@testable import Pigeon

@MainActor
final class PeerBroadcastTargetTests: XCTestCase {
  private let both = UUID()
  private let centralOnly = UUID()
  private let peripheralOnly = UUID()

  func testPeerReachedByWriteIsNotAlsoNotified() {
    XCTAssertEqual(
      PeerTransport.notificationTargets(
        subscribed: [both], reachedByWrite: [both]),
      [])
  }

  func testSubscribedCentralWithoutAWritePathIsStillNotified() {
    XCTAssertEqual(
      PeerTransport.notificationTargets(
        subscribed: [both, centralOnly], reachedByWrite: [both, peripheralOnly]),
      [centralOnly])
  }

  func testEverySubscribedCentralIsNotifiedWhenNoWritePathIsReady() {
    XCTAssertEqual(
      PeerTransport.notificationTargets(
        subscribed: [both, centralOnly], reachedByWrite: []),
      [both, centralOnly])
  }
}
