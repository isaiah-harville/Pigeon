import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

final class GroupWelcomeDropProtocolTests: XCTestCase {
  private let locator = Data((0..<32).map(UInt8.init))

  func testDepositAndFetchFramesMatchTheRelayWireFormat() throws {
    let deposit = try object(
      GroupRelayProtocol.action(
        .welcomeDeposit(
          PigeonGroupWelcomeDeposit(
            coordinationID: Data(repeating: 1, count: 32), locator: locator,
            welcome: Data([1, 2, 3]), readers: 13))))
    XCTAssertEqual(
      deposit,
      [
        "type": "deposit_welcome", "locator": locator.hexEncoded, "welcome": "AQID",
        "readers": 13,
      ])
    XCTAssertEqual(
      try object(GroupRelayProtocol.fetchWelcome(locator: locator)),
      ["type": "fetch_welcome", "locator": locator.hexEncoded])
    XCTAssertThrowsError(try GroupRelayProtocol.fetchWelcome(locator: Data([1])))
  }

  func testRelayRepliesDecodeOnlyWithAFullLocator() throws {
    XCTAssertEqual(
      try GroupRelaySocket.decode(
        frame(["type": "welcome_deposited", "locator": locator.hexEncoded])),
      .welcomeDeposited(locator: locator))
    XCTAssertEqual(
      try GroupRelaySocket.decode(
        frame(["type": "welcome_drop", "locator": locator.hexEncoded, "welcome": "AQID"])),
      .welcomeDrop(locator: locator, welcome: Data([1, 2, 3])))
    XCTAssertEqual(
      try GroupRelaySocket.decode(
        frame(["type": "welcome_missing", "locator": locator.hexEncoded])),
      .welcomeMissing(locator: locator))
    XCTAssertThrowsError(
      try GroupRelaySocket.decode(frame(["type": "welcome_missing", "locator": "00"])))
    XCTAssertThrowsError(
      try GroupRelaySocket.decode(
        frame(["type": "welcome_drop", "locator": locator.hexEncoded, "welcome": ""])))
  }

  func testAFetchItemNamesItsLocatorAndGroupRelay() throws {
    let item = PigeonCoreOutboundItem(
      id: "fetch", kind: .groupWelcomeFetch, relayURL: "https://relay.example",
      destination: locator, payload: Data([1]))
    let fetch = try item.welcomeFetch()
    XCTAssertEqual(fetch.locator, locator)
    XCTAssertEqual(
      GroupRelayTransport.endpoint(for: fetch.relayURL), URL(string: "wss://relay.example/group/ws")
    )
    let wrongKind = PigeonCoreOutboundItem(
      id: "fetch", kind: .groupMessage, relayURL: "https://relay.example",
      destination: locator, payload: Data([1]))
    XCTAssertThrowsError(try wrongKind.welcomeFetch())
  }

  private func frame(_ object: [String: Any]) throws -> Data {
    try JSONSerialization.data(withJSONObject: object)
  }

  private func object(_ data: Data) throws -> NSDictionary {
    try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? NSDictionary)
  }
}
