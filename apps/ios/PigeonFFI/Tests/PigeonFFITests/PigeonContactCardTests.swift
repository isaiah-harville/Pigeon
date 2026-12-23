import CryptoKit
import Foundation
import PigeonClientSDK
import PigeonFFI
import XCTest

final class PigeonContactCardTests: XCTestCase {
  private static let relay = "wss://relay.example/ws"

  func testACardNamesItsOwnerByMemberIDAndMailbox() throws {
    let root = try MLDSA65.PrivateKey().publicKey.rawRepresentation

    let card = try PigeonContactCard(
      rootPublicKey: root, name: "Alice", relayURLs: [Self.relay])
    let decoded = try PigeonContactCard(decoding: card.encoded)

    XCTAssertEqual(decoded, card)
    XCTAssertEqual(card.memberID, try memberId(rootPublicKey: root))
    XCTAssertEqual(card.memberID.count, 48)
    XCTAssertEqual(card.mailboxAddress, try mailboxAddress(publicKey: root))
    XCTAssertEqual(card.mailboxAddress.count, 32)
    XCTAssertEqual(card.name, "Alice")
    XCTAssertEqual(card.relayURLs, [Self.relay])
  }

  func testAnOlmEraCardIsRefusedByName() {
    XCTAssertThrowsError(try PigeonContactCard(decoding: Data([0x08, 0x03]))) {
      XCTAssertEqual($0 as? PigeonError, .LegacyContactCard)
    }
  }
}
