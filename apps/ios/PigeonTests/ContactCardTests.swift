import PigeonClientSDK
import XCTest

@testable import Pigeon

@MainActor
final class ContactCardTests: XCTestCase {
  private func card(
    seed: UInt8 = 100, name: String = "Alice", relays: [String] = []
  ) throws -> ContactCard {
    let peer = try makeCorePeer(seedByte: seed, relayURLs: relays)
    let encoded = try encodeContactCard(
      rootPublicKey: peer.identity.rootPublicKey, name: name, relayUrls: relays)
    return try ContactCard(bytes: encoded)
  }

  func testMinimalCardRoundTrip() throws {
    let card = try card()

    let decoded = try XCTUnwrap(ContactCard(scanned: card.encoded()))

    XCTAssertEqual(decoded, card)
    XCTAssertEqual(decoded.name, "Alice")
    XCTAssertEqual(decoded.relayURLs, [])
    XCTAssertEqual(decoded.memberID.count, 48)
    XCTAssertEqual(decoded.mailboxAddress.count, 32)
  }

  func testCardNamesItsOwnerByMemberID() throws {
    let peer = try makeCorePeer(seedByte: 17)

    XCTAssertEqual(peer.card.memberID, try memberId(rootPublicKey: peer.identity.rootPublicKey))
    XCTAssertEqual(
      peer.card.mailboxAddress, try mailboxAddress(publicKey: peer.identity.rootPublicKey))
  }

  func testWebSocketRelayURLsAreHonoured() throws {
    let urls = ["wss://a.example/ws", "wss://b.example/ws"]

    let decoded = ContactCard(scanned: try card(name: "Bob", relays: urls).encoded())

    XCTAssertEqual(decoded?.name, "Bob")
    XCTAssertEqual(decoded?.relayURLs.map(\.absoluteString), urls)
  }

  func testSharedContactLinkRoundTrip() throws {
    let card = try card(name: "Remote Alice", relays: ["wss://remote.example/ws"])

    let shareURL = try XCTUnwrap(card.shareURL)
    let decoded = ContactCard(scanned: shareURL.absoluteString)

    XCTAssertEqual(shareURL.scheme, "https")
    XCTAssertEqual(shareURL.host, "pigeonwire.app")
    XCTAssertEqual(shareURL.path, "/contact")
    XCTAssertNil(shareURL.query)
    XCTAssertTrue(shareURL.fragment?.hasPrefix("card=") == true)
    XCTAssertEqual(decoded, card)
  }

  /// The link travels through channels we don't control, so its payload must stay
  /// inside the base64url alphabet: a `+` would be form-decoded to a space by some
  /// intermediary and the card would arrive corrupt.
  func testSharedContactLinkPayloadIsURLSafe() throws {
    let card = try card(name: "Remote Alice", relays: ["wss://remote.example/ws"])

    let shareURL = try XCTUnwrap(card.shareURL)
    let fragment = try XCTUnwrap(URLComponents(string: shareURL.absoluteString)?.fragment)
    XCTAssertTrue(fragment.hasPrefix("card="))
    let payload = String(fragment.dropFirst("card=".count))

    let allowed = CharacterSet(charactersIn: "ABCDEFGHIJKLMNOPQRSTUVWXYZ")
      .union(CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyz0123456789-_"))
    XCTAssertTrue(
      payload.unicodeScalars.allSatisfy(allowed.contains),
      "share link payload must be base64url: \(payload)")
    XCTAssertTrue(shareURL.absoluteString.hasSuffix(payload))
  }

  func testMalformedSharedContactLinkIsRejected() {
    XCTAssertNil(ContactCard(scanned: "pigeon://contact?card=not-a-card"))
    XCTAssertNil(ContactCard(scanned: "https://example.com/?card=anything"))
    XCTAssertNil(ContactCard(scanned: "https://pigeonwire.app/not-contact?card=anything"))
  }

  func testNonWebSocketRelayURLIsNotUsed() throws {
    let card = try card(name: "Bob", relays: ["https://relay.example/private"])

    XCTAssertEqual(ContactCard(scanned: card.encoded())?.relayURLs, [])
  }

  func testAnOlmEraCardAsksForANewCard() {
    let olmEra = Data([0x08, 0x03]).base64EncodedString()

    XCTAssertThrowsError(try ContactCard(parsing: olmEra)) {
      guard case ContactCardError.legacy = $0 else {
        return XCTFail("unexpected \($0)")
      }
    }
  }

  func testGarbageIsNotACard() {
    XCTAssertNil(ContactCard(scanned: "not base64 @@@"))
    XCTAssertNil(ContactCard(scanned: Data([1, 2, 3]).base64EncodedString()))
    XCTAssertThrowsError(try ContactCard(parsing: "not base64 @@@")) {
      guard case ContactCardError.notBase64 = $0 else {
        return XCTFail("unexpected \($0)")
      }
    }
  }
}
