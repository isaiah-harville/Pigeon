import CryptoKit
import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

extension SessionCoreIntegrationTests {
  func testARestoreThatFailsPartWayStaysLockedAndCanBeRetried() throws {
    let key = SymmetricKey(size: .bits256)
    let url = FileManager.default.temporaryDirectory
      .appendingPathComponent("pigeon-restore-\(UUID().uuidString).store")
    var failing = false
    let store = EncryptedStore(
      key: key, url: url,
      io: EncryptedStoreIO(
        write: { data, target, options in
          if failing { throw CocoaError(.fileWriteOutOfSpace) }
          try data.write(to: target, options: options)
        },
        remove: { try FileManager.default.removeItem(at: $0) }))
    defer { wipeStoreFamily(store) }
    try makeFixture().manager.attachStore(store)
    let manager = try makeFixture().manager
    failing = true

    XCTAssertThrowsError(try manager.attachStore(store))
    XCTAssertFalse(manager.isUnlocked, "the unlock screen stays up and shows the failure")

    failing = false
    XCTAssertNoThrow(try manager.attachStore(store))
    XCTAssertTrue(manager.isUnlocked)
    XCTAssertTrue(manager.isPersistenceHealthy)
  }

  func testATypingSignalWhileLockedRaisesNoNotificationAndAMessageStillDoes() throws {
    let identity = try makeFixture().manager.identity
    let locked = SessionManager(identity: identity)
    defer { locked.relay?.setEnabled(false) }
    var notifications = 0
    locked.onIncomingNotification = { notifications += 1 }
    let envelope = SessionEnvelope.anonymous(
      type: .pairwise, recipient: try XCTUnwrap(locked.myMailboxAddress), payload: Data([1]))
    let relay = try XCTUnwrap(locked.relay)
    let url = try XCTUnwrap(URL(string: "wss://relay.invalid/ws"))

    relay.receiveSignal(MeshRouter().originate(envelope.encoded()).encoded(), from: url)
    XCTAssertEqual(notifications, 0)
    XCTAssertTrue(locked.lockedInbox.isEmpty)

    let packet = MeshRouter().originate(envelope.encoded()).encoded()
    XCTAssertEqual(relay.onMessage?(packet, "relay:relay.invalid"), .retryAfterRestart)
    XCTAssertEqual(notifications, 1)
  }
}
