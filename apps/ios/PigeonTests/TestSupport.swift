import CryptoKit
import Foundation
import PigeonClientSDK
import XCTest

@testable import Pigeon

/// The SDK has a `Contact` too.
typealias Contact = Pigeon.Contact

final class InMemoryKeyStore: KeyStore {
  private var data: Data?
  init(seed: Data?) { self.data = seed }
  func get() throws -> Data? { data }
  func set(_ data: Data, accessibility: KeychainAccessibility) throws { self.data = data }
  func setAccessibility(_ accessibility: KeychainAccessibility) throws {}
  func delete() throws { data = nil }
}

func randomSeed() -> Data { SymmetricKey(size: .bits256).withUnsafeBytes { Data($0) } }

/// An unlocked session on `bus`, with whatever waited for it.
@MainActor
func launchSession(seed: Data, key: SymmetricKey, file: String, bus: TestBus) async throws
  -> SessionManager
{
  try await launchSession(
    identity: IdentityManager(store: InMemoryKeyStore(seed: seed)),
    store: EncryptedStore(key: key, fileName: file), bus: bus)
}

@MainActor
func launchSession(identity: IdentityManager, store: EncryptedStore, bus: TestBus) async throws
  -> SessionManager
{
  let manager = lockedSession(identity: identity, bus: bus)
  try await manager.attachStore(store)
  await bus.settle()
  return manager
}

@MainActor
func lockedSession(identity: IdentityManager, bus: TestBus) -> SessionManager {
  SessionManager(identity: identity, background: nil) { session, _ in bus.engine(for: session) }
}

func contactCard(_ manager: SessionManager) throws -> ContactCard {
  try XCTUnwrap(manager.myCard)
}

/// Scoped keys derived from the session seed instead of the shared simulator
/// Keychain, so two sessions in one test hold distinct MLS keys and a
/// relaunched session gets its own back.
struct SeededScopedKeyStores: IdentityKeyStoreFactory {
  let seed: Data

  func makeStore(account: String) -> any KeyStore {
    InMemoryKeyStore(seed: Data(SHA256.hash(data: seed + Data(account.utf8))))
  }
}

extension SessionManager {
  /// The id other sessions know this one by.
  var memberID: Data { myMemberID! }

  func useSeededScopedKeys(_ seed: Data) {
    makeCoreIdentityProvider = { identity in
      CoreIdentityProvider(rootIdentity: identity, storeFactory: SeededScopedKeyStores(seed: seed))
    }
  }
}

func wipeStoreFamily(_ store: EncryptedStore) {
  store.wipe()
  store.companion(suffix: ".crypto").wipe()
  store.companion(suffix: ".transaction").wipe()
  store.companion(suffix: CoreCheckpointStore.companionSuffix).wipe()
  store.companion(suffix: MovedEngineState.companionSuffix).wipe()
  store.companion(suffix: CloudHistory.settingsSuffix).wipe()
  _ = store.mediaStore()?.wipe()
  _ = SessionPersistence.wipeEngine(store.engineDirectory)
}

func wipeStoreFamily(_ key: SymmetricKey, _ file: String) {
  wipeStoreFamily(EncryptedStore(key: key, fileName: file))
}

func freshStore() -> EncryptedStore {
  let store = EncryptedStore(key: SymmetricKey(size: .bits256))
  wipeStoreFamily(store)
  return store
}
