import CryptoKit
import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

/// What another member sends must never stop a session from messaging, and a
/// session an earlier version left stuck on such an event must recover.
extension MLSRelayIntegrationTests {
  private typealias Session = (manager: SessionManager, store: EncryptedStore)

  /// Owner and Bob talk before Carol joins, then Bob reacts to the owner's
  /// earlier message. Returns Bob's reaction, not yet delivered to Carol.
  private func reactToAMessageFromBeforeCarolJoined(
    owner: SessionManager, bob: SessionManager, carol: SessionManager
  ) throws -> Data {
    let coordinator = try TestCoordinator()
    let group = try formGroup(owner: owner, members: [bob], coordinator: coordinator)
    let question = try owner.sendGroupMessage(
      "Lunch?", in: group, replyToMessageID: nil, linkPreview: nil)
    XCTAssertEqual(
      bob.consumeGroupRelayMessage(try groupCiphertext(question), requestID: "lunch"), .accepted)

    let relayURL = try XCTUnwrap(URL(string: "wss://relay.example/ws"))
    try addContact(carol, to: owner, relayURL: relayURL)
    try addContact(owner, to: carol, relayURL: relayURL)
    try settle(owner, carol)
    let invited = try owner.changeGroupPolicy(
      .memberAdded, in: try XCTUnwrap(owner.groups.first), subjectIdentity: carol.myID,
      stringValue: "", boolValue: false)
    let (receipt, submission) = try admit(
      [carol], to: owner, invited: invited, through: coordinator)
    XCTAssertTrue(
      bob.consumeCoordinatorCandidate(
        receipt.publicValue, candidate: submission.candidate, requestID: "carol-joins"))

    let entry = try XCTUnwrap(
      bob.groupConversations[group.groupID]?.messages.last {
        if case .message = $0.content { return true }
        return false
      })
    return try groupCiphertext(bob.toggleGroupReaction("👍", to: entry, in: group.groupID))
  }

  private func groupCiphertext(_ sent: PigeonCoreOutput) throws -> Data {
    let item = try XCTUnwrap(sent.outbound.first { $0.kind == .groupMessage })
    guard case .append(let append) = try item.relayAction() else {
      XCTFail("Expected a group relay append")
      throw RelayError.protocolError
    }
    return append.ciphertext
  }

  private func assertMessagesBothWays(_ session: SessionManager, with peer: SessionManager) throws {
    let group = try XCTUnwrap(session.groups.first)
    for (sender, recipient, text) in [(peer, session, "group in"), (session, peer, "group out")] {
      let sent = try sender.sendGroupMessage(
        text, in: try XCTUnwrap(sender.groups.first), replyToMessageID: nil, linkPreview: nil)
      XCTAssertEqual(
        recipient.consumeGroupRelayMessage(try groupCiphertext(sent), requestID: text), .accepted)
      XCTAssertEqual(
        recipient.groupConversations[group.groupID]?.messages.last?.content,
        .message(text, replyToMessageID: nil))
    }
    for (sender, recipient, text) in [(peer, session, "chat in"), (session, peer, "chat out")] {
      let contact = try XCTUnwrap(sender.contacts.first { $0.id == recipient.memberID })
      sender.send(text, to: contact)
      try settle(sender, recipient)
      XCTAssertEqual(
        recipient.conversationStore.messages(for: sender.memberID).last?.text, text)
      XCTAssertEqual(
        sender.conversationStore.messages(for: recipient.memberID).last?.delivery, .delivered)
    }
    XCTAssertEqual(try session.coreClient?.stateSnapshot().pendingEvents, [])
  }

  /// The core applies `ciphertext` and saves its event, but the app never
  /// takes the event: the state a session stuck on it was left in.
  private func leavePending(_ ciphertext: Data, in session: Session) throws {
    let core = try XCTUnwrap(session.manager.coreClient)
    _ = try core.execute(
      PigeonCoreCommand(
        id: "stuck",
        body: .applyInbound(
          PigeonApplyInbound(kind: .groupMessage, payload: ciphertext, requestID: "stuck"))))
    XCTAssertEqual(try core.stateSnapshot().pendingEvents.count, 1)
  }

  private func relaunch(_ session: Session) throws -> SessionManager {
    let restored = SessionManager(
      identity: session.manager.identity,
      mesh: MeshService(transport: NoopTransport()))
    restored.makeCoreIdentityProvider = session.manager.makeCoreIdentityProvider
    try restored.attachStore(session.store)
    return restored
  }

  func testALateJoinerKeepsMessagingAfterAReactionToAnOlderMessage() throws {
    let (owner, bob, carol) = (try launch(seed: 91), try launch(seed: 92), try launch(seed: 93))
    defer { for session in [owner, bob, carol] { wipeStoreFamily(session.store) } }
    let reaction = try reactToAMessageFromBeforeCarolJoined(
      owner: owner.manager, bob: bob.manager, carol: carol.manager)

    XCTAssertEqual(
      carol.manager.consumeGroupRelayMessage(reaction, requestID: "like"), .accepted)

    try assertMessagesBothWays(carol.manager, with: owner.manager)
  }

  func testASessionStuckOnAReactionToAnOlderMessageRecoversOnRelaunch() throws {
    let (owner, bob, carol) = (try launch(seed: 94), try launch(seed: 95), try launch(seed: 96))
    defer { for session in [owner, bob, carol] { wipeStoreFamily(session.store) } }
    let reaction = try reactToAMessageFromBeforeCarolJoined(
      owner: owner.manager, bob: bob.manager, carol: carol.manager)
    try leavePending(reaction, in: carol)

    let restored = try relaunch(carol)

    XCTAssertTrue(restored.isUnlocked)
    try assertMessagesBothWays(restored, with: owner.manager)
  }

  func testASessionStuckOnTextThatIsNotUTF8RecoversOnRelaunch() throws {
    let (owner, bob) = (try launch(seed: 97), try launch(seed: 98))
    defer { for session in [owner, bob] { wipeStoreFamily(session.store) } }
    let group = try formGroup(
      owner: owner.manager, members: [bob.manager], coordinator: TestCoordinator())
    let text = "stuck-text-marker"
    let sent = try owner.manager.sendGroupMessage(
      text, in: group, replyToMessageID: nil, linkPreview: nil)
    try leavePending(try groupCiphertext(sent), in: bob)
    try replaceInCheckpoint(
      of: bob.store, Data(text.utf8), with: Data(repeating: 0xFF, count: text.utf8.count))

    let restored = try relaunch(bob)

    XCTAssertTrue(restored.isUnlocked)
    XCTAssertEqual(
      restored.groupConversations[group.groupID]?.messages.last?.content,
      .message(String(repeating: "\u{FFFD}", count: text.utf8.count), replyToMessageID: nil))
    try assertMessagesBothWays(restored, with: owner.manager)
  }

  /// The core refuses such text, so the test writes the event an earlier core
  /// would have saved into the checkpoint.
  private func replaceInCheckpoint(
    of store: EncryptedStore, _ original: Data, with replacement: Data
  ) throws {
    let checkpoint = try XCTUnwrap(try CoreCheckpointStore(appStore: store).load())
    var bytes = checkpoint.bytes
    let range = try XCTUnwrap(bytes.range(of: original))
    bytes.replaceSubrange(range, with: replacement)
    XCTAssertNil(bytes.range(of: original))
    XCTAssertTrue(
      store.companion(suffix: CoreCheckpointStore.companionSuffix).save(
        PersistedCoreCheckpoint(
          generation: checkpoint.generation, bytes: bytes,
          sha256: Data(SHA256.hash(data: bytes)))))
  }
}
