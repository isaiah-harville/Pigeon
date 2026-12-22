import CryptoKit
import Foundation
import PigeonClientSDK
import XCTest

@testable import PigeonFFI

/// A 1:1 chat across the FFI: a KeyPackage to the card's mailbox, a Welcome in
/// reply, then the queued request. Every leaf and binding signature is a
/// CryptoKit ML-DSA-65 signature the other core verifies.
final class PigeonPairwiseChatTests: XCTestCase {
  private final class Identity: PlatformIdentity, @unchecked Sendable {
    let root = try! MLDSA65.PrivateKey()
    private let mls = try! MLDSA65.PrivateKey()
    private let group = try! MLDSA65.PrivateKey()

    var rootPublicKey: Data { root.publicKey.rawRepresentation }

    private func key(for purpose: IdentityPurposeRequest) -> MLDSA65.PrivateKey {
      switch purpose.kind {
      case .root, .relay: root
      case .mls: mls
      case .groupCapability, .groupRecovery: group
      }
    }

    func ensurePublicKey(purpose: IdentityPurposeRequest) -> Data {
      key(for: purpose).publicKey.rawRepresentation
    }

    func sign(purpose: IdentityPurposeRequest, message: Data) throws -> Data {
      try key(for: purpose).signature(for: message)
    }
  }

  private final class Store: CheckpointStore, @unchecked Sendable {
    private let lock = NSLock()
    private var checkpoint: Checkpoint?

    func load() -> Checkpoint? { lock.withLock { checkpoint } }

    func replace(expectedGeneration: UInt64, next: Checkpoint) throws {
      try lock.withLock {
        guard checkpoint?.generation ?? 0 == expectedGeneration else {
          throw PlatformError.Conflict
        }
        checkpoint = next
      }
    }
  }

  private static let relay = "wss://relay.example/ws"

  func testACardNamesItsOwnerByMemberIDAndMailbox() throws {
    let identity = Identity()

    let card = try PigeonContactCard(
      rootPublicKey: identity.rootPublicKey, name: "Alice", relayURLs: [Self.relay])
    let decoded = try PigeonContactCard(decoding: card.encoded)

    XCTAssertEqual(decoded, card)
    XCTAssertEqual(card.memberID, try memberId(rootPublicKey: identity.rootPublicKey))
    XCTAssertEqual(card.memberID.count, 48)
    XCTAssertEqual(card.mailboxAddress, try mailboxAddress(publicKey: identity.rootPublicKey))
    XCTAssertEqual(card.mailboxAddress.count, 32)
    XCTAssertEqual(card.name, "Alice")
    XCTAssertEqual(card.relayURLs, [Self.relay])
  }

  func testAnOlmEraCardIsRefusedByName() {
    XCTAssertThrowsError(try PigeonContactCard(decoding: Data([0x08, 0x03]))) {
      XCTAssertEqual($0 as? PigeonError, .LegacyContactCard)
    }
  }

  func testBothSidesComputeTheSameSafetyNumber() throws {
    let alice = try memberId(rootPublicKey: Identity().rootPublicKey)
    let bob = try memberId(rootPublicKey: Identity().rootPublicKey)

    let number = try safetyNumber(localMemberId: alice, remoteMemberId: bob)

    XCTAssertEqual(number, try safetyNumber(localMemberId: bob, remoteMemberId: alice))
    XCTAssertEqual(number.filter(\.isNumber).count, 60)
  }

  func testARequestGoesOutAfterTheWelcomeAndNamesItsSender() throws {
    let aliceIdentity = Identity()
    let bobIdentity = Identity()
    let alice = try PigeonCoreClient(identity: aliceIdentity, store: Store())
    let bob = try PigeonCoreClient(identity: bobIdentity, store: Store())
    let aliceCard = try PigeonContactCard(
      rootPublicKey: aliceIdentity.rootPublicKey, name: "Alice", relayURLs: [Self.relay])
    let bobCard = try PigeonContactCard(
      rootPublicKey: bobIdentity.rootPublicKey, name: "Bob", relayURLs: [Self.relay])

    let keyPackage = try XCTUnwrap(
      alice.execute(
        PigeonCoreCommand(
          id: "alice-adds-bob",
          body: .registerPairwiseContact(
            PigeonRegisterPairwiseContact(
              contactCard: bobCard.encoded, relayURL: "",
              relationship: .outgoingRequest)))
      ).outbound.single)
    XCTAssertEqual(keyPackage.kind, .pairwise)
    XCTAssertEqual(keyPackage.destination, bobCard.mailboxAddress)

    let request = try alice.execute(
      PigeonCoreCommand(
        id: "alice-asks",
        body: .sendDirectApplication(
          PigeonSendDirectApplication(
            recipientMemberID: bobCard.memberID,
            application: PigeonDirectApplication(
              id: "hello",
              body: .message(
                PigeonDirectMessage(text: "hi Bob", senderTimestampMilliseconds: 1))),
            senderContactCard: aliceCard.encoded))))
    XCTAssertTrue(request.outbound.isEmpty, "queued until the chat exists")

    let welcome = try XCTUnwrap(apply(keyPackage, to: bob, id: "bob-in").outbound.single)
    XCTAssertEqual(welcome.destination, aliceCard.mailboxAddress)
    let requester = try XCTUnwrap(bob.stateSnapshot().pairwiseContacts.single)
    XCTAssertEqual(requester.memberID, aliceCard.memberID)
    XCTAssertEqual(requester.relationship, .incomingRequest)
    XCTAssertTrue(requester.established)

    let released = try XCTUnwrap(apply(welcome, to: alice, id: "alice-in").outbound.single)
    let bobState = try XCTUnwrap(alice.stateSnapshot().pairwiseContacts.single)
    XCTAssertTrue(bobState.established)
    XCTAssertEqual(bobState.identity, bobIdentity.rootPublicKey)

    let delivered = try apply(released, to: bob, id: "bob-reads")
    guard case .directApplicationReceived(let received) = delivered.events.single?.body else {
      return XCTFail("expected the request message")
    }
    XCTAssertEqual(received.senderMemberID, aliceCard.memberID)
    XCTAssertEqual(received.senderIdentity, aliceIdentity.rootPublicKey)
    XCTAssertEqual(received.senderContactCard, aliceCard.encoded)
    guard case .message(let message) = received.application.body else {
      return XCTFail("expected a text message")
    }
    XCTAssertEqual(message.text, "hi Bob")
  }

  private func apply(
    _ item: PigeonCoreOutboundItem, to client: PigeonCoreClient, id: String
  ) throws -> PigeonCoreOutput {
    try client.execute(
      PigeonCoreCommand(
        id: id,
        body: .applyInbound(
          PigeonApplyInbound(kind: .pairwise, payload: item.payload, requestID: id))))
  }
}

extension Array {
  fileprivate var single: Element? { count == 1 ? first : nil }
}
