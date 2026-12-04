import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

@MainActor
final class MeshRetryTests: XCTestCase {
  func testLockedAndFailedSaveDeliveriesRemainRetryableUntilDurableConsumption() {
    let transport = RecordingTransport()
    let mesh = MeshService(transport: transport)
    let packet = MeshPacket(packetId: MeshPacket.randomID(), ttl: 3, payload: Data([7]))
    var attempts = 0
    var isLocked = true
    var canPersist = false
    mesh.onMessage = { _, _ in
      attempts += 1
      return isLocked || !canPersist ? .retryAfterRestart : .consumed
    }

    XCTAssertEqual(transport.deliver(packet.encoded()), .retryAfterRestart)
    isLocked = false
    XCTAssertEqual(transport.deliver(packet.encoded()), .retryAfterRestart)
    canPersist = true
    XCTAssertEqual(transport.deliver(packet.encoded()), .consumed)
    XCTAssertEqual(transport.deliver(packet.encoded()), .consumed)
    XCTAssertEqual(attempts, 3)
    XCTAssertEqual(transport.sent.count, 1)
  }
}
