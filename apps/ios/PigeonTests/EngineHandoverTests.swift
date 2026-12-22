import CryptoKit
import Foundation
import PigeonClientSDK
import PigeonFFI
import XCTest

@testable import Pigeon

/// The last run of the core that versions before 2.6 drove themselves.
@MainActor
final class EngineHandoverTests: XCTestCase {
  private struct Phone {
    let session: SessionManager
    let checkpoints: InMemoryCoreCheckpointStore
    let identity: CorePeerIdentity
    let peer: CorePeerFixture
    let contact: Contact

    @MainActor
    func handOver() throws {
      try EngineHandover(session: session, identity: identity, checkpoints: checkpoints).run()
    }

    func pendingOutbound() throws -> [PigeonCoreOutboundItem] {
      try PigeonCoreClient(identity: identity, store: checkpoints).stateSnapshot()
        .pendingOutbound
    }
  }

  /// A phone on an earlier version with one open chat.
  private func makePhone(localChat: Bool) throws -> Phone {
    let identity = try CorePeerIdentity(seed: randomSeed())
    let checkpoints = InMemoryCoreCheckpointStore()
    let peer = try makeCorePeer(seedByte: 71)
    let core = try PigeonCoreClient(identity: identity, store: checkpoints)
    let card = try PigeonContactCard(
      rootPublicKey: identity.rootPublicKey, name: "Me", relayURLs: ["wss://me.invalid/ws"])
    try openChat(core, with: peer, from: ContactCard(card: card))
    let session = SessionManager(
      identity: try IdentityManager(store: InMemoryKeyStore(seed: randomSeed())), background: nil
    ) { _, _ in throw MessagingError.NotInitialized }
    let store = EncryptedStore(
      key: SymmetricKey(size: .bits256),
      url: FileManager.default.temporaryDirectory
        .appendingPathComponent("handover-\(UUID().uuidString).store"))
    addTeardownBlock { @MainActor in wipeStoreFamily(store) }
    session.restoreLoadedState(try session.persistence.attach(store))
    let contact = Contact(
      id: peer.memberID, card: peer.card.card, displayName: "Peer",
      relayURLs: peer.card.relayURLs, verifiedInPerson: true)
    session.contacts = [contact]
    if localChat { session.localChatIDs = [contact.id] }
    return Phone(
      session: session, checkpoints: checkpoints, identity: identity, peer: peer,
      contact: contact)
  }

  private func openChat(
    _ core: PigeonCoreClient, with peer: CorePeerFixture, from card: ContactCard
  ) throws {
    let hello = try core.execute(
      PigeonCoreCommand(
        id: "add-peer",
        body: .registerPairwiseContact(
          PigeonRegisterPairwiseContact(
            contactCard: peer.card.card.encoded, relayURL: "",
            ownRelayURLs: ["wss://me.invalid/ws"])))
    ).outbound
    let welcome = try peer.receive(hello, label: "hello")
    _ = try peer.client.execute(
      PigeonCoreCommand(
        id: "peer-accepts",
        body: .setPairwiseRelationship(
          PigeonSetPairwiseRelationship(memberID: card.memberID, relationship: .contact))))
    for (index, item) in welcome.enumerated() {
      _ = try core.execute(
        PigeonCoreCommand(
          id: "welcome-\(index)",
          body: .applyInbound(
            PigeonApplyInbound(
              kind: .pairwise, payload: item.payload, requestID: "welcome-\(index)"))))
    }
  }

  private func notices(_ phone: Phone) -> [String] {
    phone.session.messages(with: phone.contact).filter(\.system).map(\.text)
  }

  func testALocalChatMovesToRelaysOnceAndTellsTheContact() throws {
    let phone = try makePhone(localChat: true)
    var waiting = ChatMessage(mine: true, text: "waiting", pending: true)
    waiting.transport = .bluetooth
    XCTAssertTrue(phone.session.record(waiting, for: phone.contact.id))
    let before = Set(try phone.pendingOutbound().map(\.id))

    try phone.handOver()

    XCTAssertEqual(notices(phone), [SessionManager.movedToRelaysNotice])
    guard
      case .relay = phone.session.messages(with: phone.contact)
        .first(where: { $0.id == waiting.id })?.transport
    else { return XCTFail("a message still waiting goes over a relay") }
    let sent = try phone.pendingOutbound().filter { !before.contains($0.id) }
    try phone.peer.receive(sent, label: "moved")
    let received = try phone.peer.client.stateSnapshot().pendingEvents.compactMap { event in
      if case .directApplicationReceived(let received) = event.body {
        return received.application.body
      }
      return nil
    }
    XCTAssertEqual(received, [.transportState(.relay)])

    try phone.handOver()
    XCTAssertEqual(notices(phone).count, 1)
    XCTAssertEqual(try phone.pendingOutbound().count, before.count + 1, "told once")
  }

  func testALocalChatWithSomeoneSinceRemovedIsForgotten() throws {
    let phone = try makePhone(localChat: true)
    phone.session.contacts = []
    let before = try phone.pendingOutbound().count
    try phone.handOver()
    XCTAssertTrue(phone.session.localChatIDs.isEmpty)
    XCTAssertEqual(try phone.pendingOutbound().count, before)
  }

  func testGroupHistoryTheOldCoreStillHeldIsRecordedOnceBeforeTheImport() throws {
    let phone = try makePhone(localChat: false)
    let core = try PigeonCoreClient(identity: phone.identity, store: phone.checkpoints)
    _ = try core.execute(
      PigeonCoreCommand(
        id: "create-group",
        body: .createGroup(
          PigeonCreateGroup(
            name: "Birds", memberIdentities: [], relayURL: "wss://group.invalid/ws",
            coordinatorPublicKey: try MLDSA65.PrivateKey().publicKey.rawRepresentation))))
    let group = try XCTUnwrap(try core.stateSnapshot().groups.first)
    XCTAssertFalse(try core.stateSnapshot().pendingEvents.isEmpty)

    try phone.handOver()
    try phone.handOver()

    XCTAssertEqual(phone.session.groupConversations[group.groupID]?.messages.count, 1)
  }

  func testAnImportThatAlreadyEndedTheOldCoreHasNothingToHandOver() throws {
    let phone = try makePhone(localChat: false)
    let last = try XCTUnwrap(phone.checkpoints.load())
    let retired = Data([0xFF, 0xFF, 0xFF, 0xFF])
    XCTAssertNoThrow(try phone.handOver())
    try phone.checkpoints.replace(
      expectedGeneration: last.generation,
      next: Checkpoint(
        generation: last.generation + 1, bytes: retired,
        sha256: Data(SHA256.hash(data: retired))))
    XCTAssertThrowsError(try phone.handOver(), "damage is not an ended core")
  }
}
