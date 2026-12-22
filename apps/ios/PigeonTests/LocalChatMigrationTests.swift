import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

/// A chat that a version up to 2.4 kept on Bluetooth and local Wi-Fi.
extension SessionCoreIntegrationTests {
  /// Leaves `contact`'s chat as an older version saved it: local only.
  private func saveAsLocal(_ contact: Contact, in store: EncryptedStore) throws {
    var state = try XCTUnwrap(store.load(PersistedState.self))
    state.bluetoothContactIDs = [contact.id.base64EncodedString()]
    XCTAssertTrue(store.save(state))
  }

  private func notices(_ manager: SessionManager, _ contact: Contact) -> [String] {
    manager.messages(with: contact).filter(\.system).map(\.text)
  }

  func testALocalChatMovesToRelaysOnceAndTellsTheContact() throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    let peer = try makeCorePeer(seedByte: 71)
    let contact = try fixture.manager.establishChat(with: peer)
    _ = try peer.client.execute(
      PigeonCoreCommand(
        id: "peer-accepts",
        body: .setPairwiseRelationship(
          PigeonSetPairwiseRelationship(
            memberID: try XCTUnwrap(fixture.manager.myMemberID), relationship: .contact))))
    var waiting = ChatMessage(mine: true, text: "waiting", pending: true)
    waiting.transport = .bluetooth
    XCTAssertTrue(fixture.manager.record(waiting, for: contact.id))
    let before = Set(
      try XCTUnwrap(fixture.manager.coreClient).stateSnapshot().pendingOutbound.map(\.id))
    try saveAsLocal(contact, in: fixture.store)

    let updated = try makeFixture().manager
    try updated.attachStore(fixture.store)

    XCTAssertEqual(notices(updated, contact), [SessionManager.movedToRelaysNotice])
    guard
      case .relay = updated.messages(with: contact).first(where: { $0.id == waiting.id })?.transport
    else { return XCTFail("a message still waiting goes over a relay") }
    let sent = try XCTUnwrap(updated.coreClient).stateSnapshot().pendingOutbound
      .filter { !before.contains($0.id) }
    try peer.receive(sent, label: "moved")
    let received = try peer.client.stateSnapshot().pendingEvents.compactMap { event in
      if case .directApplicationReceived(let received) = event.body {
        return received.application.body
      }
      return nil
    }
    XCTAssertEqual(received, [.transportState(.relay)])

    let relaunched = try makeFixture().manager
    try relaunched.attachStore(fixture.store)
    XCTAssertEqual(notices(relaunched, contact), [SessionManager.movedToRelaysNotice])
    XCTAssertEqual(
      try XCTUnwrap(relaunched.coreClient).stateSnapshot().pendingOutbound.count,
      before.count + 1, "the contact is told once")
  }

  func testALocalChatWithSomeoneSinceRemovedIsForgotten() throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    let peer = try makeCorePeer(seedByte: 72)
    let contact = try fixture.manager.establishChat(with: peer)
    fixture.manager.removeContact(contact)
    try saveAsLocal(contact, in: fixture.store)

    let updated = try makeFixture().manager
    try updated.attachStore(fixture.store)

    XCTAssertTrue(updated.localChatIDs.isEmpty)
    XCTAssertTrue(updated.messages(with: contact).isEmpty)
  }

  func testAChatSaysWhatStopsItsMessages() throws {
    let saved = UserDefaults.standard.object(forKey: "pigeon.connectivity.enabled")
    defer { UserDefaults.standard.set(saved, forKey: "pigeon.connectivity.enabled") }
    ConnectivitySettings.setEnabled(true)
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    let reachable = try fixture.manager.establishChat(with: try makeCorePeer(seedByte: 73))
    let unreachable = try fixture.manager.establishChat(
      with: try makeCorePeer(seedByte: 74, relayURLs: []))

    XCTAssertEqual(fixture.manager.deliveryProblem(with: reachable), nil)
    XCTAssertEqual(fixture.manager.deliveryProblem(with: unreachable), .contactHasNoRelay)
    fixture.manager.relayURLs = []
    XCTAssertEqual(fixture.manager.deliveryProblem(with: reachable), .noRelayOfMine)
    ConnectivitySettings.setEnabled(false)
    XCTAssertEqual(fixture.manager.deliveryProblem(with: reachable), .connectivityOff)
  }
}
