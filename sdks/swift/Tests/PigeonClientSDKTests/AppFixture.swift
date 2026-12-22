// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import CryptoKit
import Foundation
import PigeonClientSDK

/// What two sessions of the Pigeon app kept after chatting, as the app wrote
/// it. See `scripts/app-import-fixture.sh`.
struct AppFixture: Decodable {
  let alice: Person
  let bob: Person
  let waitingText: String

  static func load() throws -> AppFixture {
    let root = (0..<5).reduce(URL(fileURLWithPath: #filePath)) { url, _ in
      url.deletingLastPathComponent()
    }
    let file = root.appendingPathComponent("crates/pigeon-client/src/client/tests/app_state.json")
    return try JSONDecoder().decode(AppFixture.self, from: Data(contentsOf: file))
  }

  struct Person: Decodable {
    let state: State
    let seeds: [String: Data]
    let generation: UInt64
    let checkpoint: Data

    struct State: Decodable {
      let myName: String
      let contacts: [Contact]
      let blockedContacts: [Blocked]
    }

    struct Contact: Decodable {
      let name: String
      let contactCard: Data
      let verifiedInPerson: Bool
      let cardIssuedAt: UInt64
    }

    struct Blocked: Decodable {
      let id: Data
      let name: String
    }

    var identity: SeededIdentity { SeededIdentity(seeds: seeds) }

    var checkpointRecord: Checkpoint {
      Checkpoint(
        generation: generation, bytes: checkpoint, sha256: Data(SHA256.hash(data: checkpoint)))
    }

    /// The app's state, with this person and their contacts on `relays`.
    func state(relays: [String]) -> AppState {
      AppState(
        name: state.myName, relays: relays, droppedRelays: [], formerRelays: [],
        announceRelays: false,
        contacts: state.contacts.map { contact in
          ImportedContact(
            card: contact.contactCard, name: contact.name, relays: relays, relationship: .contact,
            verifiedInPerson: contact.verifiedInPerson, cardIssuedAtMs: contact.cardIssuedAt)
        },
        blocked: state.blockedContacts.map { blocked in
          ImportedBlock(
            memberId: blocked.id.map { String(format: "%02x", $0) }.joined(), name: blocked.name)
        })
    }
  }
}

/// The app's Keychain items, by account.
final class SeededIdentity: PlatformIdentity {
  private let seeds: [String: Data]

  init(seeds: [String: Data]) { self.seeds = seeds }

  private func key(_ purpose: IdentityPurposeRequest) throws -> MLDSA65.PrivateKey {
    let group = purpose.groupId.map { String(format: "%02x", $0) }.joined()
    let account =
      switch purpose.kind {
      case .root, .relay: "identity.root.mldsa65.seed"
      case .mls: "identity.mls.mldsa65.seed"
      case .groupCapability: "identity.group.\(group).capability.mldsa65.seed"
      case .groupRecovery: "identity.group.\(group).recovery.mldsa65.seed"
      }
    guard let seed = seeds[account] else { throw PlatformError.Unavailable }
    return try MLDSA65.PrivateKey(seedRepresentation: seed, publicKey: nil)
  }

  func ensurePublicKey(purpose: IdentityPurposeRequest) throws -> Data {
    try key(purpose).publicKey.rawRepresentation
  }

  func sign(purpose: IdentityPurposeRequest, message: Data) throws -> Data {
    try key(purpose).signature(for: message)
  }
}

final class InMemoryCheckpoints: CheckpointStore, @unchecked Sendable {
  private let lock = NSLock()
  private var held: Checkpoint?

  init(_ checkpoint: Checkpoint?) { held = checkpoint }

  func load() -> Checkpoint? { lock.withLock { held } }

  func replace(expectedGeneration: UInt64, next: Checkpoint) throws {
    try lock.withLock {
      guard held?.generation ?? 0 == expectedGeneration else { throw PlatformError.Conflict }
      held = next
    }
  }
}
