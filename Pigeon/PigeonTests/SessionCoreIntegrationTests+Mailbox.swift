import CryptoKit
import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

extension SessionCoreIntegrationTests {
  /// The extension signs `MailboxProtocol.challengeTranscript` with CryptoKit
  /// and never links the core, so the transcript must be the bytes the core
  /// signs for its own mailboxes.
  func testMailboxChallengeTranscriptIsWhatTheCoreSigns() throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    try fixture.manager.executeCore(
      PigeonCoreCommand(
        id: "create-invite-group",
        body: .createGroup(
          PigeonCreateGroup(
            name: "Birds", memberIdentities: [], relayURL: "wss://relay.example/ws",
            meshEnabled: false,
            coordinatorPublicKey: try MLDSA65.PrivateKey().publicKey.rawRepresentation))))
    let group = try XCTUnwrap(fixture.manager.groups.first)
    let link = try fixture.manager.createGroupInvite(
      groupID: group.groupID, publicMode: false, expiresAt: .now + 3_600)
    let inbox = link.metadata.inboxAddress
    let nonce = try XCTUnwrap(MailboxChallengeNonce(Data((0..<32).map(UInt8.init))))

    let signature = try XCTUnwrap(fixture.manager.coreClient)
      .inviteMailboxChallengeSignature(address: inbox, nonce: nonce.bytes)

    XCTAssertTrue(
      try MLDSA65.PublicKey(rawRepresentation: inbox)
        .isValidSignature(signature, for: MailboxProtocol.challengeTranscript(nonce: nonce)))
  }

  func testSharedChallengeTranscriptEqualsTheCoreTranscript() throws {
    let nonce = try XCTUnwrap(MailboxChallengeNonce(Data((0..<32).map { UInt8(255 - $0) })))
    XCTAssertEqual(
      MailboxProtocol.challengeTranscript(nonce: nonce),
      try mailboxChallengeTranscript(nonce: nonce.bytes))
    XCTAssertEqual(MailboxProtocol.challengeTranscript(nonce: nonce).count, 59)
  }

  func testSpoolConfigurationNamesTheMailboxOfTheRootKey() throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    let root = fixture.manager.identity.publicKey

    fixture.manager.publishSpoolConfiguration()

    XCTAssertEqual(
      SharedMailboxConfig.load()?.mailboxHex, try mailboxAddress(publicKey: root).hexEncoded)
  }

  func testCreateGroupRefusesAClassicalCoordinatorKey() async throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    fixture.manager.resolveGroupCoordinatorKey = { _ in Data(repeating: 9, count: 32) }

    do {
      _ = try await fixture.manager.createGroup(
        name: "Birds", memberIDs: [], relayURL: try XCTUnwrap(URL(string: "wss://relay.example")))
      XCTFail("Expected an invalid coordinator key")
    } catch {
      XCTAssertEqual(error as? SessionManager.GroupCreationError, .invalidCoordinatorKey)
    }
    XCTAssertEqual(fixture.manager.groups, [])
  }
  func testAnInviteEnvelopeRedeliveredAfterACrashBeforeTheAckIsAcknowledged() throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    try fixture.manager.executeCore(
      PigeonCoreCommand(
        id: "create-replay-group",
        body: .createGroup(
          PigeonCreateGroup(
            name: "Birds", memberIdentities: [], relayURL: "wss://relay.example/ws",
            meshEnabled: false,
            coordinatorPublicKey: try MLDSA65.PrivateKey().publicKey.rawRepresentation))))
    let group = try XCTUnwrap(fixture.manager.groups.first)
    let link = try fixture.manager.createGroupInvite(
      groupID: group.groupID, publicMode: false, expiresAt: .now + 3_600)
    let joiner = try makeCorePeer(seedByte: 41)
    let join = try joiner.client.execute(
      PigeonCoreCommand(
        id: "join-replay",
        body: .startGroupInviteJoin(
          PigeonStartGroupInviteJoin(
            ticket: link.ticket,
            nowMilliseconds: Int64(Date.now.timeIntervalSince1970 * 1_000)))))
    let request = try XCTUnwrap(join.outbound.first { $0.kind == .groupInviteRequest })
    let inbox = link.metadata.inboxAddress
    let requestID = "invite-relay-1"
    XCTAssertEqual(
      fixture.manager.groupInviteRelay.onEnvelope?(inbox, request.payload, requestID), true)

    let relaunched = try makeFixture().manager
    try relaunched.attachStore(fixture.store)

    XCTAssertEqual(
      relaunched.groupInviteRelay.onEnvelope?(inbox, request.payload, requestID), true,
      "the relay redelivers an envelope whose ack was lost; the core already applied it")
    XCTAssertEqual(relaunched.groupInvites.first?.requests.count, 1)
  }
}
