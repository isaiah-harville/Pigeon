import CryptoKit
import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

extension SessionCoreIntegrationTests {
  private func relaySession() throws -> (manager: SessionManager, store: EncryptedStore) {
    let fixture = try makeFixture()
    let manager = SessionManager(identity: fixture.manager.identity)
    manager.useSeededScopedKeys(Data(repeating: 23, count: 32))
    try manager.attachStore(fixture.store)
    return (manager, fixture.store)
  }

  func testAMessageShowsSentOnlyOnceARelayHasIt() throws {
    let (manager, store) = try relaySession()
    defer {
      manager.relay?.setEnabled(false)
      manager.pairwiseRelay?.disconnect()
      wipeStoreFamily(store)
    }
    let peer = try makeCorePeer(seedByte: 95, relayURLs: ["wss://peer.relay.invalid/ws"])
    let contact = try manager.establishChat(with: peer)

    manager.send("hello", to: contact)

    let message = try XCTUnwrap(manager.messages(with: contact).last { !$0.system })
    XCTAssertEqual(message.delivery, .sending)
    XCTAssertEqual(try manager.livePairwiseRelay.onEffectDelivered?(message.id.uuidString), true)
    XCTAssertEqual(manager.messages(with: contact).last { !$0.system }?.delivery, .sent)
    XCTAssertEqual(
      try SessionPersistence().attach(store).conversations[contact.id]?.last?.delivery, .sent,
      "a relaunch still shows it as sent")
  }

  func testAMessageWaitingForTheContactsAppIsNotMarkedAsFailed() throws {
    let (manager, store) = try relaySession()
    defer {
      manager.relay?.setEnabled(false)
      manager.pairwiseRelay?.disconnect()
      wipeStoreFamily(store)
    }
    let peer = try makeCorePeer(seedByte: 96, relayURLs: ["wss://peer.relay.invalid/ws"])
    XCTAssertTrue(manager.addContact(peer.card, admission: .outgoingRequest))
    let contact = try XCTUnwrap(manager.contacts.first)

    manager.send("introduction", to: contact)
    manager.reconcileDeliveryStatuses(now: Date() + 3_600)

    XCTAssertEqual(manager.messages(with: contact).last { !$0.system }?.delivery, .sending)
  }

  func testAJoinRequestNamesAKnownContactAndShowsTheirSafetyNumber() throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    let peer = try makeCorePeer(seedByte: 97)
    XCTAssertTrue(fixture.manager.addContact(peer.card, admission: .verifiedInPerson))
    let contact = try XCTUnwrap(fixture.manager.contacts.first)

    let known = fixture.manager.joinRequester(peer.identity.rootPublicKey)
    XCTAssertEqual(known.contact?.id, contact.id)
    XCTAssertEqual(known.safetyNumber, fixture.manager.safetyNumber(with: contact))
    XCTAssertEqual(
      fixture.manager.groupMemberName(peer.identity.rootPublicKey), contact.displayName)

    let stranger = try makeCorePeer(seedByte: 98)
    let unknown = fixture.manager.joinRequester(stranger.identity.rootPublicKey)
    XCTAssertNil(unknown.contact)
    XCTAssertEqual(unknown.safetyNumber.filter(\.isNumber).count, 60)
    XCTAssertNotEqual(unknown.safetyNumber, known.safetyNumber)
  }

  func testARefusedEditSaysSoAndAnUnchangedOneIsAccepted() throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    let contact = try fixture.manager.establishChat(with: try makeCorePeer(seedByte: 99))
    var old = ChatMessage(mine: true, text: "first", delivery: .delivered, system: false)
    old.date = Date() - 3_600
    XCTAssertTrue(fixture.manager.record(old, for: contact.id))

    XCTAssertFalse(fixture.manager.edit(old, to: "second", in: contact))
    XCTAssertTrue(fixture.manager.edit(old, to: "first ", in: contact))
    XCTAssertEqual(fixture.manager.messages(with: contact).last?.text, "first")
  }
}
