import CryptoKit
import Foundation
import PigeonClientSDK
import XCTest

@testable import Pigeon
@testable import PigeonFFI

final class CorePeerIdentity: PlatformIdentity, @unchecked Sendable {
  let root: MLDSA65.PrivateKey
  private let mls: MLDSA65.PrivateKey
  private let group: MLDSA65.PrivateKey

  init(seed: Data) throws {
    root = try MLDSA65.PrivateKey(seedRepresentation: seed, publicKey: nil)
    mls = try MLDSA65.PrivateKey(
      seedRepresentation: Data(SHA256.hash(data: seed + Data("mls".utf8))), publicKey: nil)
    group = try MLDSA65.PrivateKey(
      seedRepresentation: Data(SHA256.hash(data: seed + Data("group".utf8))), publicKey: nil)
  }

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

final class InMemoryCoreCheckpointStore: CheckpointStore, @unchecked Sendable {
  private let lock = NSLock()
  private var checkpoint: Checkpoint?

  func load() -> Checkpoint? {
    lock.withLock { checkpoint }
  }

  func replace(expectedGeneration: UInt64, next: Checkpoint) throws {
    try lock.withLock {
      guard checkpoint?.generation ?? 0 == expectedGeneration else {
        throw PlatformError.Conflict
      }
      checkpoint = next
    }
  }
}

/// A bare core peer: its own client and its version 4 card.
struct CorePeerFixture {
  let identity: CorePeerIdentity
  let client: PigeonCoreClient
  let card: ContactCard

  var memberID: Data { card.memberID }
}

func makeCorePeer(seedByte: UInt8, relayURLs: [String] = ["wss://relay.example/ws"]) throws
  -> CorePeerFixture
{
  let identity = try CorePeerIdentity(seed: Data(repeating: seedByte, count: 32))
  let client = try PigeonCoreClient(identity: identity, store: InMemoryCoreCheckpointStore())
  let card = try PigeonContactCard(
    rootPublicKey: identity.rootPublicKey, name: "Peer \(seedByte)", relayURLs: relayURLs)
  return CorePeerFixture(identity: identity, client: client, card: ContactCard(card: card))
}

extension CorePeerFixture {
  /// Applies every pairwise envelope in `items` to this peer and returns what
  /// it sends back.
  @discardableResult
  func receive(_ items: [Pigeon_Wire_V1_OutboundItem], label: String) throws
    -> [Pigeon_Wire_V1_OutboundItem]
  {
    try items.enumerated().filter { $0.element.kind == .pairwise }.flatMap { index, item in
      try client.apply(item, id: "\(label)-\(index)")
    }
  }
}

extension PigeonCoreClient {
  func run(_ id: String, _ body: Pigeon_Wire_V1_ClientCommand.OneOf_Body) throws
    -> [Pigeon_Wire_V1_OutboundItem]
  {
    var command = Pigeon_Wire_V1_ClientCommand()
    command.commandID = id
    command.body = body
    return try execute(command).outbound
  }

  func apply(_ item: Pigeon_Wire_V1_OutboundItem, id: String) throws
    -> [Pigeon_Wire_V1_OutboundItem]
  {
    var inbound = Pigeon_Wire_V1_ApplyInbound()
    inbound.kind = item.kind
    inbound.payload = item.payload
    inbound.requestID = id
    return try run(id, .applyInbound(inbound))
  }

  func add(_ card: ContactCard) throws -> [Pigeon_Wire_V1_OutboundItem] {
    var register = Pigeon_Wire_V1_RegisterPairwiseContact()
    register.contactCard = card.card.encoded
    register.relationship = .contact
    register.ownRelayUrls = ["wss://me.invalid/ws"]
    return try run("add", .registerPairwiseContact(register))
  }

  func accept(_ memberID: Data) throws {
    var relationship = Pigeon_Wire_V1_SetPairwiseRelationship()
    relationship.memberID = memberID
    relationship.relationship = .contact
    _ = try run("accept", .setPairwiseRelationship(relationship))
  }
}
