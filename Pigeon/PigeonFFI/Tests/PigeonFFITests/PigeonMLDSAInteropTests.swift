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

  private func identityBundle(
    key: MLDSA65.PrivateKey, signedDomain: String = "Pigeon.IdentityBinding.v1"
  ) throws -> Pigeon_Wire_V1_IdentityBundle {
    let curveKey = Curve25519.KeyAgreement.PrivateKey().publicKey.rawRepresentation
    var bundle = Pigeon_Wire_V1_IdentityBundle()
    bundle.identityKey = key.publicKey.rawRepresentation
    bundle.curveIdentityKey = curveKey
    bundle.bindingSignature = try key.signature(for: Data(signedDomain.utf8) + curveKey)
    return bundle
  }

  func testRustVerifiesACryptoKitSignature() throws {
    let key = try MLDSA65.PrivateKey()
    let bundle = try identityBundle(key: key)

    let parsed = try parseIdentityBundle(encoded: try bundle.serializedData())

    XCTAssertEqual(parsed.identityKey, key.publicKey.rawRepresentation)
    XCTAssertEqual(parsed.identityKey.count, pigeonSigningPublicKeyBytes)
    XCTAssertEqual(bundle.bindingSignature.count, pigeonSignatureBytes)
  }

  func testRustRejectsACryptoKitSignatureFromAnotherDomainOrKey() throws {
    let key = try MLDSA65.PrivateKey()
    let wrongDomain = try identityBundle(key: key, signedDomain: "Pigeon.Prekey.v1")
    XCTAssertThrowsError(try parseIdentityBundle(encoded: try wrongDomain.serializedData())) {
      XCTAssertEqual($0 as? PigeonError, .InvalidSignature)
    }

    var wrongKey = try identityBundle(key: key)
    wrongKey.identityKey = try MLDSA65.PrivateKey().publicKey.rawRepresentation
    XCTAssertThrowsError(try parseIdentityBundle(encoded: try wrongKey.serializedData())) {
      XCTAssertEqual($0 as? PigeonError, .InvalidSignature)
    }

    var classicalKey = try identityBundle(key: key)
    classicalKey.identityKey = Curve25519.Signing.PrivateKey().publicKey.rawRepresentation
    XCTAssertThrowsError(try parseIdentityBundle(encoded: try classicalKey.serializedData()))

    var truncated = try identityBundle(key: key)
    truncated.bindingSignature.removeLast()
    XCTAssertThrowsError(try parseIdentityBundle(encoded: try truncated.serializedData()))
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
    XCTAssertEqual(signature.count, pigeonSignatureBytes)
    XCTAssertTrue(mailboxKey.isValidSignature(signature, for: nonce))
    XCTAssertTrue(mailboxKey.isValidSignature(signature, for: nonce, context: Data()))
    XCTAssertFalse(mailboxKey.isValidSignature(signature, for: Data(repeating: 41, count: 32)))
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
