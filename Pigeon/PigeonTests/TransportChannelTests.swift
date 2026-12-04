import XCTest

@testable import Pigeon

final class TransportChannelTests: XCTestCase {

  func testRelayPeerIDParsesHost() {
    XCTAssertEqual(
      TransportChannel(peerID: "relay:relay.example.com"),
      .relay(host: "relay.example.com"))
  }

  func testRelayPeerIDWithEmptyHost() {
    XCTAssertEqual(TransportChannel(peerID: "relay:"), .relay(host: ""))
  }

  func testRelayHostMayContainColons() {
    XCTAssertEqual(
      TransportChannel(peerID: "relay:192.0.2.1:8443"),
      .relay(host: "192.0.2.1:8443"))
  }

  func testBluetoothPeerIDIsBluetooth() {
    XCTAssertEqual(
      TransportChannel(peerID: "8E1F2C3D-0000-1111-2222-333344445555"),
      .bluetooth)
  }

  func testEmptyPeerIDIsBluetooth() {
    XCTAssertEqual(TransportChannel(peerID: ""), .bluetooth)
  }

  func testRoundTripsThroughCodable() throws {
    for channel in [TransportChannel.bluetooth, .relay(host: "r.example")] {
      let data = try JSONEncoder().encode(channel)
      XCTAssertEqual(try JSONDecoder().decode(TransportChannel.self, from: data), channel)
    }
  }
}
