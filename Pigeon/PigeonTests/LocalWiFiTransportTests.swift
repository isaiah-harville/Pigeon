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
}
