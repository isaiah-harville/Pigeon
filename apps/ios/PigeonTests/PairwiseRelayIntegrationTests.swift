import CryptoKit
import Foundation
import PigeonClientSDK
import PigeonFFI
import XCTest

@testable import Pigeon

@MainActor
final class PairwiseRelayIntegrationTests: XCTestCase {
  func testRelayFramesDeliverRequestAcceptanceAndOrdinaryMessage() throws {
    let senderKey = SymmetricKey(size: .bits256)
    let recipientKey = SymmetricKey(size: .bits256)
    let senderFile = "relay-integration-sender-\(UUID().uuidString).store"
    let recipientFile = "relay-integration-recipient-\(UUID().uuidString).store"
    defer {
      wipeStoreFamily(senderKey, senderFile)
      wipeStoreFamily(recipientKey, recipientFile)
    }
    let sender = try launch(EncryptedStore(key: senderKey, fileName: senderFile))
    let recipient = try launch(EncryptedStore(key: recipientKey, fileName: recipientFile))
    let relayURL = try XCTUnwrap(URL(string: "wss://relay.example/ws"))
    sender.relayURLs = [relayURL]
    recipient.relayURLs = [relayURL]
    sender.setMyName("Sender")
    recipient.setMyName("Recipient")

    let recipientCard = try XCTUnwrap(recipient.myCard)
    XCTAssertTrue(sender.addContact(recipientCard, admission: .outgoingRequest))
    let recipientOnSender = try XCTUnwrap(
      sender.contacts.first { $0.id == recipient.memberID })

    sender.send("First contact", to: recipientOnSender)
    XCTAssertEqual(
      try relayFrames(from: sender, to: recipient).count, 1,
      "only the KeyPackage goes out before the chat exists")
    try settle(sender, recipient)

    let senderOnRecipient = try XCTUnwrap(
      recipient.contacts.first { $0.id == sender.memberID })
    XCTAssertEqual(recipient.incomingMessageRequests.map(\.id), [sender.memberID])
    XCTAssertEqual(recipient.messages(with: senderOnRecipient).last?.text, "First contact")
    let introduction = try XCTUnwrap(sender.messages(with: recipientOnSender).last)
    XCTAssertEqual(introduction.delivery, .delivered)

    recipient.acceptMessageRequest(from: senderOnRecipient)
    try settle(sender, recipient)
    XCTAssertEqual(
      sender.contacts.first { $0.id == recipient.memberID }?.requestState,
      ContactRequestState.none)

    sender.send("After acceptance", to: recipientOnSender)
    try settle(sender, recipient)

    XCTAssertEqual(
      recipient.messages(with: senderOnRecipient).last { !$0.system }?.text,
      "After acceptance")
    XCTAssertEqual(
      sender.messages(with: recipientOnSender).last { $0.text == "After acceptance" }?.delivery,
      .delivered)
  }

  func testContactRemovedAndReAddedReopensTheChat() throws {
    let aliceKey = SymmetricKey(size: .bits256)
    let bobKey = SymmetricKey(size: .bits256)
    let aliceFile = "relay-re-add-alice-\(UUID().uuidString).store"
    let bobFile = "relay-re-add-bob-\(UUID().uuidString).store"
    defer {
      wipeStoreFamily(aliceKey, aliceFile)
      wipeStoreFamily(bobKey, bobFile)
    }
    let alice = try launch(EncryptedStore(key: aliceKey, fileName: aliceFile))
    let bob = try launch(EncryptedStore(key: bobKey, fileName: bobFile))
    alice.setMyName("Alice")
    bob.setMyName("Bob")
    let bobOnAlice = try addInPerson(bob, to: alice)
    let aliceOnBob = try addInPerson(alice, to: bob)
    alice.send("Before", to: bobOnAlice)
    try settle(alice, bob)
    bob.send("Reply", to: aliceOnBob)
    try settle(alice, bob)
    XCTAssertEqual(alice.messages(with: bobOnAlice).last { !$0.system }?.text, "Reply")

    alice.removeContact(bobOnAlice)
    let bobAgain = try addInPerson(bob, to: alice)
    alice.send("Back again", to: bobAgain)
    try settle(alice, bob)
    XCTAssertEqual(bob.messages(with: aliceOnBob).last { !$0.system }?.text, "Back again")

    bob.send("Welcome back", to: aliceOnBob)
    try settle(alice, bob)
    XCTAssertEqual(
      alice.messages(with: bobAgain).last { !$0.system }?.text, "Welcome back")
  }

  /// Spool-and-ack: the extension moved the envelope off the relay while the
  /// phone was locked, so the app's drain is now the only delivery path. It
  /// must deliver exactly once, even if the same envelope also arrived live.
  func testSpooledEnvelopeIsDeliveredOnceAfterUnlock() throws {
    let aliceKey = SymmetricKey(size: .bits256)
    let bobKey = SymmetricKey(size: .bits256)
    let aliceFile = "spool-alice-\(UUID().uuidString).store"
    let bobFile = "spool-bob-\(UUID().uuidString).store"
    let spoolDirectory = FileManager.default.temporaryDirectory
      .appendingPathComponent("spool-\(UUID().uuidString)", isDirectory: true)
    defer {
      wipeStoreFamily(aliceKey, aliceFile)
      wipeStoreFamily(bobKey, bobFile)
      try? FileManager.default.removeItem(at: spoolDirectory)
    }
    let alice = try launch(EncryptedStore(key: aliceKey, fileName: aliceFile))
    let bob = try launch(EncryptedStore(key: bobKey, fileName: bobFile))
    alice.setMyName("Alice")
    bob.setMyName("Bob")
    let bobOnAlice = try addInPerson(bob, to: alice)
    let aliceOnBob = try addInPerson(alice, to: bob)
    try settle(alice, bob)
    let spool = MailboxSpool(directory: spoolDirectory)
    bob.mailboxSpool = spool

    alice.send("While you were locked", to: bobOnAlice)
    let frames = try relayFrames(from: alice, to: bob)
    for frame in frames { try spool.store(frame) }

    XCTAssertEqual(bob.drainMailboxSpool(), frames.count)
    XCTAssertTrue(try spool.entries().isEmpty)
    XCTAssertEqual(
      bob.messages(with: aliceOnBob).filter { !$0.system }.map(\.text),
      ["While you were locked"])

    for frame in frames {
      XCTAssertEqual(bob.receive(frame), .consumed)
      try spool.store(frame)
    }
    XCTAssertEqual(bob.drainMailboxSpool(), frames.count)
    XCTAssertEqual(bob.messages(with: aliceOnBob).filter { !$0.system }.count, 1)
  }

  func relayFrames(from sender: SessionManager, to recipient: SessionManager) throws
    -> [Data]
  {
    let snapshot = try XCTUnwrap(sender.coreClient).stateSnapshot()
    return try snapshot.pendingOutbound
      .filter { $0.kind == .pairwise && $0.destination == recipient.myMailboxAddress }
      .map { item in
        let frame = try PairwiseRelayProtocol.publish(
          recipient: item.destination, payload: item.payload, requestID: nil, delivery: nil)
        let object = try XCTUnwrap(
          JSONSerialization.jsonObject(with: frame) as? [String: String])
        return try XCTUnwrap(Data(base64Encoded: try XCTUnwrap(object["ciphertext"])))
      }
  }

  func addInPerson(_ peer: SessionManager, to manager: SessionManager) throws -> Contact {
    let card = try XCTUnwrap(peer.myCard)
    XCTAssertTrue(manager.addContact(card, admission: .verifiedInPerson))
    return try XCTUnwrap(manager.contacts.first { $0.id == peer.memberID })
  }

  func launch(_ store: EncryptedStore) throws -> SessionManager {
    let seed = randomSeed()
    let identity = try IdentityManager(
      store: InMemoryKeyStore(seed: seed))
    let manager = SessionManager(identity: identity, relay: nil, pairwiseRelay: nil)
    manager.useSeededScopedKeys(seed)
    try manager.attachStore(store)
    return manager
  }

  /// Relays pending envelopes both ways until neither side has any left: the
  /// KeyPackage, the Welcome, then the messages queued behind them.
  func settle(_ first: SessionManager, _ second: SessionManager) throws {
    for _ in 0..<8 {
      let delivered =
        try deliverPending(from: first, to: second)
        + deliverPending(from: second, to: first)
      if delivered == 0 { return }
    }
    XCTFail("envelopes kept flowing")
  }

  @discardableResult
  func deliverPending(from sender: SessionManager, to recipient: SessionManager) throws -> Int {
    let snapshot = try XCTUnwrap(sender.coreClient).stateSnapshot()
    let mailbox = try XCTUnwrap(recipient.myMailboxAddress)
    let items = snapshot.pendingOutbound.filter {
      $0.kind == .pairwise && $0.destination == mailbox
    }
    for item in items {
      let frame = try PairwiseRelayProtocol.publish(
        recipient: mailbox, payload: item.payload, requestID: nil, delivery: nil)
      let object = try XCTUnwrap(
        JSONSerialization.jsonObject(with: frame) as? [String: String])
      XCTAssertEqual(object["recipient"], mailbox.hexEncoded)
      let encoded = try XCTUnwrap(object["ciphertext"])
      let ciphertext = try XCTUnwrap(Data(base64Encoded: encoded))
      XCTAssertEqual(try MeshPacket(decoding: ciphertext).ttl, 1)
      XCTAssertEqual(recipient.receive(ciphertext), .consumed)
      XCTAssertTrue(sender.acknowledgeCoreOutbound(item.id))
    }
    return items.count
  }
}
