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

  /// A crash can leave received events in the checkpoint. The next unlock
  /// applies each one once.
  func testEventsLeftByACrashAreAppliedOnceOnTheNextUnlock() throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    let peer = try makeCorePeer(seedByte: 92)
    let contact = try fixture.manager.establishChat(with: peer)
    let me = try XCTUnwrap(fixture.manager.myMemberID)
    _ = try peer.client.execute(
      PigeonCoreCommand(
        id: "peer-accepts",
        body: .setPairwiseRelationship(
          PigeonSetPairwiseRelationship(memberID: me, relationship: .contact))))
    let core = try XCTUnwrap(fixture.manager.coreClient)
    let acknowledged = try core.stateSnapshot().pendingOutbound.count
    let messageID = UUID().uuidString
    let bodies: [PigeonDirectApplication.Body] = [
      .message(PigeonDirectMessage(text: "one", senderTimestampMilliseconds: 1)),
      .edit(messageID: messageID, text: "two"), .edit(messageID: messageID, text: "three"),
    ]
    for (index, body) in bodies.enumerated() {
      let sent = try peer.client.execute(
        PigeonCoreCommand(
          id: "peer-sends-\(index)",
          body: .sendDirectApplication(
            PigeonSendDirectApplication(
              recipientMemberID: me,
              application: PigeonDirectApplication(
                id: index == 0 ? messageID : UUID().uuidString, body: body),
              localOnly: false))))
      for item in sent.outbound {
        _ = try core.execute(
          PigeonCoreCommand(
            id: "crash-\(index)",
            body: .applyInbound(
              PigeonApplyInbound(
                kind: .pairwise, payload: item.payload, requestID: "crash-\(index)"))))
      }
    }
    XCTAssertEqual(try core.stateSnapshot().pendingEvents.count, 3)

    let relaunched = try makeFixture().manager
    try relaunched.attachStore(fixture.store)

    let message = try XCTUnwrap(relaunched.messages(with: contact).last { !$0.system })
    XCTAssertEqual(message.text, "three")
    XCTAssertEqual(message.edits?.earlierVersions, ["one", "two"])
    XCTAssertEqual(
      try relaunched.coreClient?.stateSnapshot().pendingOutbound.count, acknowledged + 1,
      "one message gets one receipt")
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
