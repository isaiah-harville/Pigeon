import CryptoKit
import Foundation
import SwiftProtobuf
import XCTest

@testable import PigeonFFI

/// CryptoKit's ML-DSA-65 and pigeon-core's RustCrypto `ml-dsa` must accept each
/// other's keys and signatures byte for byte, with the empty context.
final class PigeonMLDSAInteropTests: XCTestCase {
  private final class Identity: PlatformIdentity, @unchecked Sendable {
    private let root = try! MLDSA65.PrivateKey()
    private let mls = try! MLDSA65.PrivateKey()
    private let capability = try! MLDSA65.PrivateKey()
    private let recovery = try! MLDSA65.PrivateKey()

    private func key(for purpose: IdentityPurposeRequest) -> MLDSA65.PrivateKey {
      switch purpose.kind {
      case .root, .relay: root
      case .mls: mls
      case .groupCapability: capability
      case .groupRecovery: recovery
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

  func testCryptoKitVerifiesARustSignature() throws {
    let client = try PigeonCoreClient(identity: Identity(), store: Store())
    _ = try client.execute(
      PigeonCoreCommand(
        id: "create",
        body: .createGroup(
          PigeonCreateGroup(
            name: "Birds", memberIdentities: [], relayURL: "wss://relay.example",
            meshEnabled: false,
            coordinatorPublicKey: try MLDSA65.PrivateKey().publicKey.rawRepresentation))))
    let groupID = try XCTUnwrap(client.stateSnapshot().groups.first?.groupID)
    let now: Int64 = 1_800_000_000_000
    _ = try client.execute(
      PigeonCoreCommand(
        id: "invite",
        body: .createGroupInvite(
          PigeonCreateGroupInvite(
            groupID: groupID, mode: .private,
            expiresAtMilliseconds: now + 60_000, nowMilliseconds: now))))
    let ticket = try XCTUnwrap(client.stateSnapshot().groupInvites.first?.ticket)
    let address = try parseGroupInviteTicket(encoded: ticket, nowMs: now).inboxAddress
    let nonce = Data(repeating: 42, count: 32)

    let signature = try client.inviteMailboxChallengeSignature(address: address, nonce: nonce)

    let mailboxKey = try MLDSA65.PublicKey(rawRepresentation: address)
    let transcript = Data("pigeon/mailbox-challenge/v1".utf8) + nonce
    XCTAssertEqual(signature.count, pigeonSignatureBytes)
    XCTAssertTrue(mailboxKey.isValidSignature(signature, for: transcript))
    XCTAssertTrue(mailboxKey.isValidSignature(signature, for: transcript, context: Data()))
    XCTAssertFalse(mailboxKey.isValidSignature(signature, for: nonce))
    XCTAssertFalse(
      mailboxKey.isValidSignature(
        signature, for: Data("pigeon/mailbox-challenge/v1".utf8) + Data(repeating: 41, count: 32)))
  }

  /// The joiner's KeyPackage leaf and the binding over its MLS key are
  /// CryptoKit signatures; the owner's core accepts the KeyPackage only after
  /// OpenMLS verifies them, and only then stages the add commit.
  func testOpenMLSAcceptsACryptoKitSignedKeyPackage() throws {
    let owner = try PigeonCoreClient(identity: Identity(), store: Store())
    let joiner = try PigeonCoreClient(identity: Identity(), store: Store())
    let now: Int64 = 1_800_000_000_000
    _ = try owner.execute(
      PigeonCoreCommand(
        id: "create",
        body: .createGroup(
          PigeonCreateGroup(
            name: "Birds", memberIdentities: [], relayURL: "wss://relay.example",
            meshEnabled: false,
            coordinatorPublicKey: try MLDSA65.PrivateKey().publicKey.rawRepresentation))))
    let groupID = try XCTUnwrap(owner.stateSnapshot().groups.first?.groupID)
    _ = try owner.execute(
      PigeonCoreCommand(
        id: "invite",
        body: .createGroupInvite(
          PigeonCreateGroupInvite(
            groupID: groupID, mode: .public,
            expiresAtMilliseconds: now + 60_000, nowMilliseconds: now))))
    let ticket = try XCTUnwrap(owner.stateSnapshot().groupInvites.first?.ticket)

    let request = try XCTUnwrap(
      joiner.execute(
        PigeonCoreCommand(
          id: "start",
          body: .startGroupInviteJoin(
            PigeonStartGroupInviteJoin(ticket: ticket, nowMilliseconds: now)))
      )
      .outbound.first)
    let reply = try XCTUnwrap(
      owner.execute(inboxEnvelope(request, id: "request", now: now)).outbound.first)
    XCTAssertEqual(reply.kind, .groupInviteReply)
    let material = try XCTUnwrap(
      joiner.execute(
        PigeonCoreCommand(
          id: "reply",
          body: .applyGroupInviteReply(
            PigeonApplyGroupInviteReply(
              replyAddress: reply.destination, ciphertext: reply.payload,
              nowMilliseconds: now)))
      )
      .outbound.first)
    XCTAssertEqual(material.kind, .groupInviteMaterial)

    let staged = try owner.execute(inboxEnvelope(material, id: "material", now: now))

    XCTAssertEqual(staged.outbound.map(\.kind), [.groupCoordinator])
  }

  private func inboxEnvelope(
    _ item: PigeonCoreOutboundItem, id: String, now: Int64
  ) -> PigeonCoreCommand {
    PigeonCoreCommand(
      id: id,
      body: .applyGroupInviteInboxEnvelope(
        PigeonApplyGroupInviteInboxEnvelope(
          inboxAddress: item.destination, ciphertext: item.payload, nowMilliseconds: now)))
  }
}
