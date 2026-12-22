import CryptoKit
import Foundation
import PigeonClientSDK
import PigeonFFI
import XCTest

@testable import Pigeon

@MainActor
final class EngineImportStateTests: XCTestCase {
  private let now = Date(timeIntervalSince1970: 1_800_000_000)

  private func contact(_ relays: [String], preferred: String?) throws -> Contact {
    let root = try MLDSA65.PrivateKey().publicKey.rawRepresentation
    let card = try PigeonContactCard(rootPublicKey: root, name: "Bob", relayURLs: [])
    return Contact(
      id: card.memberID, card: card, displayName: "Bob",
      relayURLs: relays.compactMap(URL.init(string:)),
      preferredRelayURL: preferred.flatMap(URL.init(string:)), verifiedInPerson: true,
      cardIssuedAt: 7)
  }

  private func state(
    relays: [String] = [], dropped: DroppedRelays = DroppedRelays(),
    contacts: [Contact] = [], groupFormerRelays: [String] = [], own: Data = Data()
  ) -> AppState {
    AppState(
      EngineImportSource(
        name: "Alice", relays: relays.compactMap(URL.init(string:)), dropped: dropped,
        contacts: contacts, blocked: [], groupFormerRelays: groupFormerRelays,
        ownMemberID: own),
      now: now)
  }

  func testARelaySavedWithCredentialsIsImportedWithoutThem() throws {
    let bob = try contact(
      ["wss://user:pass@bob.example/ws"], preferred: "wss://user:pass@bob.example/ws")
    let state = state(
      relays: ["wss://user:pass@a.example/ws", "wss://a.example/ws"], contacts: [bob])
    XCTAssertEqual(state.relays, ["wss://a.example/ws"])
    XCTAssertEqual(state.contacts.first?.relays, ["wss://bob.example/ws"])
    XCTAssertEqual(state.contacts.first?.preferredRelay, "wss://bob.example/ws")
  }

  func testAUserWithEveryRelayOffIsImportedWithNone() {
    XCTAssertEqual(state().relays, [])
  }

  func testAContactListedTwiceOrNamingThisUserIsImportedOnceOrNotAtAll() throws {
    let bob = try contact([], preferred: nil)
    let me = try contact([], preferred: nil)
    let state = state(contacts: [bob, bob, me], own: me.id)
    XCTAssertEqual(state.contacts.map(\.card), [bob.card?.encoded])
  }

  func testAContactKeepsItsTrustAndNewestCardTime() throws {
    let imported = try XCTUnwrap(state(contacts: [contact([], preferred: nil)]).contacts.first)
    XCTAssertTrue(imported.verifiedInPerson)
    XCTAssertEqual(imported.cardIssuedAtMs, 7)
    XCTAssertEqual(imported.relationship, .contact)
  }

  func testAPreferredRelayTheContactNoLongerHasIsLeftOut() throws {
    let bob = try contact(["wss://bob.example/ws"], preferred: "wss://old.example/ws")
    XCTAssertNil(state(contacts: [bob]).contacts.first?.preferredRelay)
  }

  func testDroppedRelaysKeepTheirReceiptsAndDrainedOnesOnlyTheirAttachments() throws {
    let reading = try XCTUnwrap(URL(string: "wss://reading.example/ws"))
    let drained = try XCTUnwrap(URL(string: "wss://drained.example/ws"))
    var dropped = DroppedRelays()
    dropped.change(from: [drained], to: [], now: now)
    XCTAssertFalse(dropped.drained(drained, now: now))
    dropped.announced([])
    XCTAssertTrue(dropped.drained(drained, now: now))
    dropped.change(from: [reading], to: [], now: now)
    dropped.announced(["B2", "A1"])
    dropped.moved()

    let state = state(dropped: dropped)

    let milliseconds = Int64(1_800_000_000_000)
    XCTAssertEqual(state.droppedRelays.map(\.url), [reading.absoluteString])
    XCTAssertEqual(state.droppedRelays.first?.awaiting, ["A1", "B2"])
    XCTAssertEqual(state.droppedRelays.first?.droppedAtMs, milliseconds)
    XCTAssertEqual(state.formerRelays.map(\.url), [drained.absoluteString])
    XCTAssertEqual(state.formerRelays.first?.leftAtMs, milliseconds)
    XCTAssertTrue(state.announceRelays)
  }

  func testARelayAGroupLeftIsStillFetchedFrom() {
    let state = state(groupFormerRelays: ["wss://group.example/ws", "wss://group.example/ws"])
    XCTAssertEqual(state.formerRelays.map(\.url), ["wss://group.example/ws"])
    XCTAssertEqual(state.formerRelays.first?.leftAtMs, now.unixMilliseconds)
  }
}
