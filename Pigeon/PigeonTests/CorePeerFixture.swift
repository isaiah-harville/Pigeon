import CryptoKit
import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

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
  func receive(_ items: [PigeonCoreOutboundItem], label: String) throws
    -> [PigeonCoreOutboundItem]
  {
    var replies: [PigeonCoreOutboundItem] = []
    for (index, item) in items.enumerated() where item.kind == .pairwise {
      let id = "\(label)-\(index)"
      replies += try client.execute(
        PigeonCoreCommand(
          id: id,
          body: .applyInbound(
            PigeonApplyInbound(kind: .pairwise, payload: item.payload, requestID: id)))
      ).outbound
    }
    return replies
  }
}

extension SessionManager {
  /// Adds `peer`'s card, then runs the KeyPackage to the peer's core and its
  /// Welcome back, so the chat exists on both sides.
  @discardableResult
  func establishChat(
    with peer: CorePeerFixture, admission: ContactAdmission = .verifiedInPerson
  ) throws -> Contact {
    XCTAssertTrue(addContact(peer.card, admission: admission))
    let keyPackages = try XCTUnwrap(coreClient).stateSnapshot().pendingOutbound.filter {
      $0.destination == peer.card.mailboxAddress
    }
    XCTAssertEqual(keyPackages.count, 1, "adding a contact sends one KeyPackage")
    let welcome = try peer.receive(keyPackages, label: "key-package")
    for item in keyPackages { XCTAssertTrue(acknowledgeCoreOutbound(item.id)) }
    for (index, item) in welcome.enumerated() {
      let requestID = "welcome-\(peer.memberID.prefix(4).hexEncoded)-\(index)"
      XCTAssertEqual(consumePairwiseMessage(item.payload, requestID: requestID), .consumed)
    }
    let contact = try XCTUnwrap(contacts.first { $0.id == peer.memberID })
    XCTAssertEqual(contact.rootIdentity, peer.identity.rootPublicKey)
    return contact
  }
}

/// Whether `pigeon_client::route` sends `item` over nearby links when the
/// recipient is reached there: true for a KeyPackage or Welcome.
func routesAsChatOpener(_ item: PigeonCoreOutboundItem) -> Bool {
  let links = PigeonCoreOutboundItem.pairwiseDeliveries([item]).first?.links
  guard case .relayAndNearbyIfReachable = links else { return false }
  return true
}
