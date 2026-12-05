import Foundation
import XCTest

@testable import Pigeon

/// A relay the user drops may still hold mail that contacts deposited before
/// they learned of the move, so the app keeps reading it.
@MainActor
final class RelayDrainTests: XCTestCase {
  private let keys = ["pigeon.relay.urls", "pigeon.relay.disabled", "pigeon.relay.dropped"]
  private var saved: [String: Any] = [:]
  private var managers: [SessionManager] = []
  private let oldRelay = URL(string: "wss://old.relay.invalid/ws")!
  private let newRelay = URL(string: "wss://new.relay.invalid/ws")!

  override func setUp() {
    super.setUp()
    for key in keys {
      saved[key] = UserDefaults.standard.object(forKey: key)
      UserDefaults.standard.removeObject(forKey: key)
    }
    RelaySettings.setEntries([
      RelayEntry(url: oldRelay, enabled: true),
      RelayEntry(url: RelaySettings.recommendedURL, enabled: false),
    ])
  }

  override func tearDown() {
    for manager in managers { manager.relay?.setEnabled(false) }
    managers = []
    for key in keys {
      UserDefaults.standard.set(saved[key], forKey: key)
    }
    super.tearDown()
  }

  func testADroppedRelayIsStillReadAfterTheMove() throws {
    let identity = try makeIdentity()
    let manager = launch(identity)

    move(manager)

    let relay = try XCTUnwrap(manager.relay)
    XCTAssertEqual(relay.connections[newRelay]?.authenticate, true)
    XCTAssertEqual(
      relay.connections[oldRelay]?.authenticate, true, "the dropped relay is still read")
    XCTAssertEqual(manager.relayURLs, [newRelay], "only the new relay is advertised")
  }

  func testADroppedRelayIsStillReadAfterRelaunch() throws {
    let identity = try makeIdentity()
    move(launch(identity))

    let relaunched = launch(identity)

    XCTAssertEqual(relaunched.relay?.connections[oldRelay]?.authenticate, true)
  }

  func testTheNotificationExtensionStillDrainsADroppedRelay() throws {
    let identity = try makeIdentity()
    let manager = launch(identity)

    move(manager)

    let spooled = try XCTUnwrap(SharedMailboxConfig.load()?.relayURLs)
    XCTAssertTrue(spooled.contains(newRelay))
    XCTAssertTrue(spooled.contains(oldRelay))
  }

  private func move(_ manager: SessionManager) {
    manager.setRelayEntries([
      RelayEntry(url: newRelay, enabled: true),
      RelayEntry(url: RelaySettings.recommendedURL, enabled: false),
    ])
  }

  private func makeIdentity() throws -> IdentityManager {
    try IdentityManager(store: InMemoryKeyStore(seed: randomSeed()))
  }

  private func launch(_ identity: IdentityManager) -> SessionManager {
    let manager = SessionManager(identity: identity)
    managers.append(manager)
    return manager
  }
}
