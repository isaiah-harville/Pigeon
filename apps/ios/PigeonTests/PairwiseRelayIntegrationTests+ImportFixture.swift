import CryptoKit
import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

/// Writes the state two real sessions of this app hold after chatting, which
/// pigeon-client's tests import into the SDK. Run it with
/// `scripts/app-import-fixture.sh` and commit the file. The people in it are
/// made up, and their keys come from fixed seeds that nothing else uses.
extension PairwiseRelayIntegrationTests {
  private struct Fixture: Encodable {
    let alice: Person
    let bob: Person
    /// The text Alice's app had queued and no relay had taken.
    let waitingText: String
  }

  private struct Person: Encodable {
    let state: PersistedState
    let relays: [String]
    /// Keychain account to seed, for every key the app keeps.
    let seeds: [String: Data]
    let generation: UInt64
    let checkpoint: Data
  }

  func testWriteTheImportFixture() async throws {
    guard let path = ProcessInfo.processInfo.environment["PIGEON_IMPORT_FIXTURE"] else {
      throw XCTSkip("set by scripts/app-import-fixture.sh")
    }
    let relay = try XCTUnwrap(URL(string: "wss://relay.example/ws"))
    let key = SymmetricKey(size: .bits256)
    let files = ["alice", "bob", "mallory"].map { "import-fixture-\($0).store" }
    files.forEach { wipeStoreFamily(key, $0) }
    defer { files.forEach { wipeStoreFamily(key, $0) } }
    let stores = files.map { EncryptedStore(key: key, fileName: $0) }
    let sessions = try zip(stores, [0xa1, 0xb0, 0x3a] as [UInt8]).map { store, byte in
      let session = try launch(store, seed: Data(repeating: byte, count: 32))
      session.relayURLs = [relay]
      return session
    }
    let (alice, bob, mallory) = (sessions[0], sessions[1], sessions[2])
    zip(sessions, ["Alice", "Bob", "Mallory"]).forEach { $0.setMyName($1) }

    let bobOnAlice = try addInPerson(bob, to: alice)
    let aliceOnBob = try addInPerson(alice, to: bob)
    let malloryOnAlice = try addInPerson(mallory, to: alice)
    alice.send("Before the import", to: bobOnAlice)
    bob.send("And back", to: aliceOnBob)
    try settle(alice, bob)
    alice.blockContact(malloryOnAlice)
    alice.resolveGroupCoordinatorKey = { _ in
      try MLDSA65.PrivateKey().publicKey.rawRepresentation
    }
    _ = try await alice.createGroup(name: "Birds", memberIDs: [], relayURL: relay)
    let waiting = "Written before the import, sent after"
    alice.send(waiting, to: bobOnAlice)

    let encoder = JSONEncoder()
    encoder.outputFormatting = [.sortedKeys]
    let fixture = Fixture(
      alice: try person(alice, stores[0], seedByte: 0xa1),
      bob: try person(bob, stores[1], seedByte: 0xb0),
      waitingText: waiting)
    let json = try encoder.encode(fixture) + Data("\n".utf8)
    try json.write(to: URL(fileURLWithPath: path))
  }

  private func launch(_ store: EncryptedStore, seed: Data) throws -> SessionManager {
    let identity = try IdentityManager(store: InMemoryKeyStore(seed: seed))
    let manager = SessionManager(identity: identity, relay: nil, pairwiseRelay: nil)
    manager.useSeededScopedKeys(seed)
    try manager.attachStore(store)
    return manager
  }

  private func person(
    _ session: SessionManager, _ store: EncryptedStore, seedByte: UInt8
  ) throws -> Person {
    let root = Data(repeating: seedByte, count: 32)
    let scoped = SeededScopedKeyStores(seed: root)
    var seeds = [IdentityManager.rootAccount: root]
    var accounts = ["identity.mls.mldsa65.seed"]
    for group in session.groups {
      for suffix in ["capability", "recovery"] {
        accounts.append("identity.group.\(group.groupID.hexEncoded).\(suffix).mldsa65.seed")
      }
    }
    for account in accounts {
      XCTAssertTrue(CoreIdentityProvider.isScopedIdentityAccount(account))
      seeds[account] = try scoped.makeStore(account: account).get()
    }
    var state = try XCTUnwrap(store.load(PersistedState.self))
    state.conversations = [:]
    state.groupConversations = [:]
    let checkpoint = try XCTUnwrap(try session.coreCheckpointStore?.load())
    return Person(
      state: state, relays: session.relayURLs.map(\.absoluteString), seeds: seeds,
      generation: checkpoint.generation, checkpoint: checkpoint.bytes)
  }
}
