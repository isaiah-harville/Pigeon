import MultipeerConnectivity
import PigeonFFI
import XCTest

@testable import Pigeon

@MainActor
final class LocalWiFiTransportTests: XCTestCase {

  func testWifiSenderIdClassifiesAsLocalWiFi() {
    XCTAssertEqual(TransportChannel(peerID: "wifi:P-1A2B3C4D"), .localWiFi)
  }

  func testOtherSenderIdsStillClassifyCorrectly() {
    XCTAssertEqual(
      TransportChannel(peerID: "relay:relay.example.com"), .relay(host: "relay.example.com"))
    XCTAssertEqual(TransportChannel(peerID: "5B1C0D0D-2A7B-44E8-9C92"), .bluetooth)
  }

  func testLocalLinkSetIsBluetoothPlusWiFi() {
    XCTAssertEqual(TransportKind.local, [.bluetooth, .localWiFi])
    XCTAssertFalse(TransportKind.local.contains(.relay), "local mode never uses the relay")
  }

  func testAllIncludesEveryLink() {
    XCTAssertEqual(TransportKind.all, [.bluetooth, .localWiFi, .relay])
  }

  func testExactlyOneSideInvites() {
    let a = "P-aaaa1111"
    let b = "P-bbbb2222"
    XCTAssertNotEqual(
      LocalWiFiTransport.shouldInvite(myName: a, peerName: b),
      LocalWiFiTransport.shouldInvite(myName: b, peerName: a))
  }

  func testEqualNamesNeitherInvites() {
    XCTAssertFalse(LocalWiFiTransport.shouldInvite(myName: "P-same", peerName: "P-same"))
  }

  func testServiceTypeIsValidBonjour() {
    let type = LocalWiFiTransport.serviceType
    XCTAssertLessThanOrEqual(type.count, 15, "Bonjour service types are limited to 15 characters")
    XCTAssertEqual(type, type.lowercased())
    XCTAssertTrue(type.allSatisfy { $0.isLowercase || $0.isNumber || $0 == "-" })
  }

  func testAFrameOfExactlyOneMeshMessageReachesTheSessionLayer() async {
    let transport = LocalWiFiTransport(enabled: true)
    let received = await receivedSizes(
      on: transport, frames: [maxFrameBytes], sentinel: 1)
    XCTAssertEqual(received, [maxFrameBytes, 1])
  }

  func testAFrameOneByteOverTheMeshLimitNeverReachesTheSessionLayer() async {
    let transport = LocalWiFiTransport(enabled: true)
    let received = await receivedSizes(
      on: transport, frames: [maxFrameBytes + 1], sentinel: 1)
    XCTAssertEqual(received, [1])
  }

  func testRepeatedOversizedFramesNeverReachTheSessionLayer() async {
    let transport = LocalWiFiTransport(enabled: true)
    let received = await receivedSizes(
      on: transport, frames: Array(repeating: 4 * maxFrameBytes, count: 50), sentinel: 1)
    XCTAssertEqual(received, [1])
  }

  private var maxFrameBytes: Int { Int(meshLimits().maxMessageBytes) }

  private func receivedSizes(
    on transport: LocalWiFiTransport, frames: [Int], sentinel: Int
  ) async -> [Int] {
    let peer = MCPeerID(displayName: "P-remote01")
    let session = MCSession(peer: MCPeerID(displayName: "P-local001"))
    let delivered = expectation(description: "sentinel frame delivered")
    var sizes: [Int] = []
    transport.onMessage = { data, _ in
      sizes.append(data.count)
      if data.count == sentinel { delivered.fulfill() }
      return .consumed
    }
    for size in frames {
      transport.session(session, didReceive: Data(count: size), fromPeer: peer)
    }
    transport.session(session, didReceive: Data(count: sentinel), fromPeer: peer)
    await fulfillment(of: [delivered], timeout: 5)
    return sizes
  }
}

final class MultipeerInboundBudgetTests: XCTestCase {

  func testABusyPeerIsRefusedWhileAnotherPeerIsStillAdmitted() {
    var budget = MultipeerInboundBudget(maxFrameBytes: 100, maxBytesInFlightPerPeer: 250)
    XCTAssertTrue(budget.admit(byteCount: 100, from: "a"))
    XCTAssertTrue(budget.admit(byteCount: 100, from: "a"))
    XCTAssertFalse(budget.admit(byteCount: 100, from: "a"))
    XCTAssertTrue(budget.admit(byteCount: 100, from: "b"))

    budget.release(byteCount: 100, from: "a")
    XCTAssertTrue(budget.admit(byteCount: 100, from: "a"))
  }

  func testAPeerFloodingTinyFramesIsCappedByFrameCount() {
    var budget = MultipeerInboundBudget(maxFrameBytes: 100, maxBytesInFlightPerPeer: .max)
    for _ in 0..<MultipeerInboundBudget.maxFramesInFlightPerPeer {
      XCTAssertTrue(budget.admit(byteCount: 1, from: "a"))
    }
    XCTAssertFalse(budget.admit(byteCount: 1, from: "a"))
  }

  func testTheMeshBudgetAdmitsOneFullMessageAndRefusesOneByteMore() {
    var budget = MultipeerInboundBudget.meshBounded()
    let max = Int(meshLimits().maxMessageBytes)
    XCTAssertFalse(budget.admit(byteCount: max + 1, from: "a"))
    XCTAssertTrue(budget.admit(byteCount: max, from: "a"))
  }
}
