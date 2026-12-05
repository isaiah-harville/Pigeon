import CryptoKit
import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

extension SessionCoreIntegrationTests {
  private static let relayKeys = [
    "pigeon.relay.urls", "pigeon.relay.disabled", "pigeon.relay.dropped",
  ]

  private func preservingRelaySettings() -> () -> Void {
    let saved = Self.relayKeys.map { UserDefaults.standard.object(forKey: $0) }
    UserDefaults.standard.removeObject(forKey: "pigeon.relay.dropped")
    return {
      for (key, value) in zip(Self.relayKeys, saved) {
        UserDefaults.standard.set(value, forKey: key)
      }
    }
  }

  private func onlyRelay(_ url: URL) -> [RelayEntry] {
    [
      RelayEntry(url: url, enabled: true),
      RelayEntry(url: RelaySettings.recommendedURL, enabled: false),
    ]
  }

  private func cardUpdates(
    _ items: [PigeonCoreOutboundItem], to peer: CorePeerFixture, label: String
  ) throws -> [String] {
    try peer.receive(items, label: label)
    return try peer.client.stateSnapshot().pendingEvents.compactMap { event in
      guard case .directApplicationReceived(let received) = event.body,
        case .contactCardUpdate(let card, _) = received.application.body
      else { return nil }
      return try PigeonContactCard(decoding: card).relayURLs.joined(separator: " ")
    }
  }

  func testAMoveLeftUnannouncedIsAnnouncedOnceOnRelaunch() throws {
    let restore = preservingRelaySettings()
    defer { restore() }
    let old = try XCTUnwrap(URL(string: "wss://old.relay.example/ws"))
    let new = try XCTUnwrap(URL(string: "wss://new.relay.example/ws"))
    RelaySettings.setEntries(onlyRelay(old))
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    let peer = try makeCorePeer(seedByte: 76)
    _ = try fixture.manager.establishChat(with: peer)
    _ = try peer.client.execute(
      PigeonCoreCommand(
        id: "peer-accepts",
        body: .setPairwiseRelationship(
          PigeonSetPairwiseRelationship(
            memberID: try XCTUnwrap(fixture.manager.myMemberID), relationship: .contact))))
    let before = Set(
      try XCTUnwrap(fixture.manager.coreClient).stateSnapshot().pendingOutbound.map(\.id))

    fixture.manager.isIdentityMoveFrozen = true
    fixture.manager.setRelayEntries(onlyRelay(new))
    let unannounced = UserDefaults.standard.data(forKey: "pigeon.relay.dropped")

    func relaunch() throws -> [PigeonCoreOutboundItem] {
      let restored = SessionManager(
        identity: fixture.manager.identity, mesh: MeshService(transport: NoopTransport()))
      try restored.attachStore(fixture.store)
      return try XCTUnwrap(restored.coreClient).stateSnapshot().pendingOutbound
        .filter { !before.contains($0.id) }
    }

    let first = try relaunch()
    XCTAssertEqual(
      try cardUpdates(first, to: peer, label: "relaunch"), [new.absoluteString],
      "the relaunch finishes announcing the move")
    XCTAssertFalse(
      try relaunch().contains { !first.map(\.id).contains($0.id) },
      "an announced move is not announced again")

    UserDefaults.standard.set(unannounced, forKey: "pigeon.relay.dropped")
    XCTAssertEqual(
      try relaunch().map(\.id), first.map(\.id),
      "finishing an announcement a crash interrupted reuses the same update ids")
  }

  func testIdentityMoveCarriesTheDroppedRelaysStillBeingRead() throws {
    let restore = preservingRelaySettings()
    defer { restore() }
    let old = try XCTUnwrap(URL(string: "wss://old.relay.example/ws"))
    let new = try XCTUnwrap(URL(string: "wss://new.relay.example/ws"))
    RelaySettings.setEntries(onlyRelay(old))
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    fixture.manager.setRelayEntries(onlyRelay(new))
    XCTAssertEqual(fixture.manager.drainingRelayURLs, [old])

    let archive = try fixture.manager.prepareIdentityMoveArchive(transferID: UUID())
    defer { fixture.manager.cancelIdentityMove() }
    let moved = try IdentityMoveArchive.decode(archive.encode())

    XCTAssertEqual(moved.relayURLs, [new.absoluteString])
    XCTAssertEqual(moved.droppedRelays, RelaySettings.droppedRelays)
    XCTAssertEqual(moved.droppedRelays?.reading(now: Date()), [old])
  }
  private func pairedWithAcceptingPeer(
    _ manager: SessionManager, seed: UInt8
  ) throws -> CorePeerFixture {
    let peer = try makeCorePeer(seedByte: seed)
    _ = try manager.establishChat(with: peer)
    _ = try peer.client.execute(
      PigeonCoreCommand(
        id: "peer-accepts",
        body: .setPairwiseRelationship(
          PigeonSetPairwiseRelationship(
            memberID: try XCTUnwrap(manager.myMemberID), relationship: .contact))))
    return peer
  }

  private func twoRelays() throws -> (kept: URL, broken: URL) {
    let kept = try XCTUnwrap(URL(string: "wss://kept.relay.invalid/ws"))
    let broken = try XCTUnwrap(URL(string: "wss://broken.relay.invalid/ws"))
    RelaySettings.setEntries([
      RelayEntry(url: kept, enabled: true),
      RelayEntry(url: broken, enabled: true),
      RelayEntry(url: RelaySettings.recommendedURL, enabled: false),
    ])
    return (kept, broken)
  }

  func testARelayFoundIncompatibleIsAnnouncedToContacts() throws {
    let restore = preservingRelaySettings()
    defer { restore() }
    let (kept, broken) = try twoRelays()
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    let manager = SessionManager(identity: fixture.manager.identity)
    defer { manager.relay?.setEnabled(false) }
    try manager.attachStore(fixture.store)
    let peer = try pairedWithAcceptingPeer(manager, seed: 78)
    let core = try XCTUnwrap(manager.coreClient)
    let before = Set(try core.stateSnapshot().pendingOutbound.map(\.id))

    try XCTUnwrap(manager.relay).onCompatibilityChange?([broken])

    let sent = try core.stateSnapshot().pendingOutbound.filter { !before.contains($0.id) }
    XCTAssertEqual(manager.relayURLs, [kept])
    XCTAssertEqual(
      try cardUpdates(sent, to: peer, label: "incompatible"), [kept.absoluteString],
      "contacts stop delivering to a relay this device no longer advertises")
  }

  func testARelayFoundIncompatibleBeforeTheStoreLoadsIsAnnouncedOnceItLoads() throws {
    let restore = preservingRelaySettings()
    defer { restore() }
    let (kept, broken) = try twoRelays()
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    let peer = try pairedWithAcceptingPeer(fixture.manager, seed: 79)
    let before = Set(
      try XCTUnwrap(fixture.manager.coreClient).stateSnapshot().pendingOutbound.map(\.id))

    let relaunched = SessionManager(identity: fixture.manager.identity)
    defer { relaunched.relay?.setEnabled(false) }
    try XCTUnwrap(relaunched.relay).onCompatibilityChange?([broken])
    try relaunched.attachStore(fixture.store)

    let sent = try XCTUnwrap(relaunched.coreClient).stateSnapshot().pendingOutbound
      .filter { !before.contains($0.id) }
    XCTAssertEqual(
      try cardUpdates(sent, to: peer, label: "cold-incompatible"), [kept.absoluteString],
      "a change seen while locked waits for the contacts to load")
  }
  func testIdentityMoveKeepsTheRelaysTheUserTurnedOff() throws {
    let restore = preservingRelaySettings()
    defer { restore() }
    let mine = try XCTUnwrap(URL(string: "wss://mine.relay.example/ws"))
    let off = try XCTUnwrap(URL(string: "wss://off.relay.example/ws"))
    let entries = [
      RelayEntry(url: mine, enabled: true),
      RelayEntry(url: RelaySettings.recommendedURL, enabled: false),
      RelayEntry(url: off, enabled: false),
    ]
    RelaySettings.setEntries(entries)
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    let archive = try fixture.manager.prepareIdentityMoveArchive(transferID: UUID())
    defer { fixture.manager.cancelIdentityMove() }
    let moved = try IdentityMoveArchive.decode(archive.encode())
    for key in Self.relayKeys { UserDefaults.standard.removeObject(forKey: key) }

    RelaySettings.setEntries(
      IdentityMoveStage.relayEntries(
        enabled: moved.relayURLs, disabled: moved.disabledRelayURLs ?? []))

    XCTAssertEqual(Set(RelaySettings.entries()), Set(entries))
    XCTAssertEqual(RelaySettings.urls(), [mine])
  }
}
