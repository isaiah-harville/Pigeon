import CryptoKit
import Foundation
import SwiftProtobuf
import XCTest

@testable import PigeonFFI

final class PigeonFFIRoundTripTests: XCTestCase {

  private final class TestPlatformIdentity: PlatformIdentity, @unchecked Sendable {
    let root = try! MLDSA65.PrivateKey()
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

  private final class TestCheckpointStore: CheckpointStore, @unchecked Sendable {
    private let lock = NSLock()
    private var checkpoint: Checkpoint?
    private let failReplacement: Bool

    init(failReplacement: Bool = false) {
      self.failReplacement = failReplacement
    }

    func load() -> Checkpoint? {
      lock.withLock { checkpoint }
    }

    func replace(expectedGeneration: UInt64, next: Checkpoint) throws {
      try lock.withLock {
        if failReplacement { throw PlatformError.Unavailable }
        guard checkpoint?.generation ?? 0 == expectedGeneration else {
          throw PlatformError.Conflict
        }
        checkpoint = next
      }
    }
  }

  private func createGroupCommand() -> Pigeon_Wire_V1_ClientCommand {
    var create = Pigeon_Wire_V1_CreateGroup()
    create.name = "Birds"
    create.memberIdentities = [
      try! MLDSA65.PrivateKey().publicKey.rawRepresentation,
      try! MLDSA65.PrivateKey().publicKey.rawRepresentation,
    ]
    create.relayURL = "https://relay.example"
    create.coordinatorPublicKey = try! MLDSA65.PrivateKey().publicKey.rawRepresentation

    var command = Pigeon_Wire_V1_ClientCommand()
    command.version = pigeonCoreProtocolVersion
    command.commandID = "swift-ffi-create"
    command.createGroup = create
    return command
  }

  func testTransactionalClientPersistsBeforeReturningOutput() throws {
    let store = TestCheckpointStore()
    let client = try PigeonCoreClient(identity: TestPlatformIdentity(), store: store)

    let output = try client.execute(createGroupCommand())

    XCTAssertEqual(output.checkpointGeneration, 1)
    XCTAssertTrue(output.outbound.isEmpty)
    XCTAssertEqual(store.load()?.generation, 1)
  }

  func testPairwiseControlCommandsEncodeWithoutExposingMLSObjects() throws {
    let card = Data([1, 2, 3])
    let register = try PigeonCoreCommand(
      id: "register",
      body: .registerPairwiseContact(
        PigeonRegisterPairwiseContact(
          contactCard: card, relayURL: "https://relay.example"))
    )
    .proto()
    XCTAssertEqual(register.registerPairwiseContact.contactCard, card)

    let recipient = Data(repeating: 7, count: 32)
    let send = try PigeonCoreCommand(
      id: "send",
      body: .sendPairwiseControl(
        PigeonSendPairwiseControl(
          recipientIdentity: recipient, contentKind: .groupWelcome,
          payload: Data([4, 5, 6])))
    )
    .proto()
    XCTAssertEqual(send.sendPairwiseControl.recipientIdentity, recipient)
    XCTAssertEqual(send.sendPairwiseControl.contentKind, .groupWelcome)
  }

  func testTransactionalClientReturnsNoOutputWhenPersistenceFails() throws {
    let client = try PigeonCoreClient(
      identity: TestPlatformIdentity(), store: TestCheckpointStore(failReplacement: true))

    XCTAssertThrowsError(try client.execute(createGroupCommand()))
    XCTAssertEqual(try client.checkpointGeneration(), 0)
  }

}
