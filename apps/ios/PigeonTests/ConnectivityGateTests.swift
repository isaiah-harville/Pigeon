import CryptoKit
import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

/// Turning Connectivity off, or freezing the phone for a move, closes every
/// relay connection and keeps later core commands from opening one.
extension SessionCoreIntegrationTests {
  private func withOnlineSession(
    _ body: (SessionManager, EncryptedStore, Contact) async throws -> Void
  ) async throws {
    let saved = UserDefaults.standard.object(forKey: "pigeon.connectivity.enabled")
    ConnectivitySettings.setEnabled(true)
    let fixture = try makeFixture()
    let manager = SessionManager(identity: fixture.manager.identity)
    defer {
      manager.setConnectivityEnabled(false)
      UserDefaults.standard.set(saved, forKey: "pigeon.connectivity.enabled")
      wipeStoreFamily(fixture.store)
    }
    manager.useSeededScopedKeys(Data(repeating: 23, count: 32))
    try manager.attachStore(fixture.store)
    let peer = try makeCorePeer(seedByte: 91, relayURLs: ["wss://peer.relay.invalid/ws"])
    let contact = try manager.establishChat(with: peer)
    _ = try manager.executeCore(
      PigeonCoreCommand(
        id: "create-gate-group",
        body: .createGroup(
          PigeonCreateGroup(
            name: "Birds", memberIdentities: [], relayURL: "wss://group.relay.invalid/ws",
            coordinatorPublicKey: try MLDSA65.PrivateKey().publicKey.rawRepresentation))))
    manager.send("queued", to: contact)
    XCTAssertFalse(manager.groupRelay.openGroups.isEmpty, "the session starts connected")
    XCTAssertFalse(try manager.livePairwiseRelay.openRelays.isEmpty, "the session starts connected")
    try await body(manager, fixture.store, contact)
  }

  private func assertOffline(_ manager: SessionManager, _ message: String) throws {
    XCTAssertTrue(manager.groupRelay.openGroups.isEmpty, message)
    XCTAssertTrue(try manager.livePairwiseRelay.openRelays.isEmpty, message)
  }

  func testTurningConnectivityOffClosesEveryRelayAndSendingKeepsThemClosed() async throws {
    try await withOnlineSession { manager, _, contact in
      manager.setConnectivityEnabled(false)
      try assertOffline(manager, "off closes every connection")

      manager.send("while off", to: contact)
      manager.setAppActive(true)
      await manager.refreshChats()
      try assertOffline(manager, "nothing opens a connection while off")

      manager.setConnectivityEnabled(true)
      XCTAssertFalse(manager.groupRelay.openGroups.isEmpty)
      XCTAssertFalse(try manager.livePairwiseRelay.openRelays.isEmpty, "the queued messages go out")
    }
  }

  func testUnlockingWithConnectivityOffOpensNoRelay() async throws {
    try await withOnlineSession { manager, store, _ in
      manager.setConnectivityEnabled(false)
      let relaunched = SessionManager(identity: manager.identity)
      relaunched.useSeededScopedKeys(Data(repeating: 23, count: 32))
      try relaunched.attachStore(store)
      try assertOffline(relaunched, "unlocking respects the setting")
    }
  }

  func testCleanSlateClosesEveryRelay() async throws {
    try await withOnlineSession { manager, _, _ in
      do {
        try await manager.prepareCleanSlate(identitySeed: Data()) {}
        XCTFail("an empty seed is refused")
      } catch {}
      try assertOffline(manager, "the old identity stops talking to relays")
      XCTAssertEqual(manager.relay?.isEnabled, false)
    }
  }

  func testAFrozenPhoneStaysOfflineWhenConnectivityIsTurnedOn() async throws {
    try await withOnlineSession { manager, _, _ in
      manager.freezeForIdentityMove()
      try assertOffline(manager, "a move closes every connection")
      manager.setConnectivityEnabled(true)
      try assertOffline(manager, "the setting does not end the freeze")
      XCTAssertEqual(manager.relay?.isEnabled, false)
      manager.cancelIdentityMove()
      XCTAssertEqual(manager.relay?.isEnabled, true)
      XCTAssertFalse(manager.groupRelay.openGroups.isEmpty)
    }
  }
}
