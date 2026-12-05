import CryptoKit
import Foundation

enum IdentityManagerError: Error, Equatable {
  case missingStoredIdentity
  case invalidSeed
}

enum IdentityCreationPolicy: Equatable {
  case allowCreation
  case existingOnly
}

/// Non-secret installation evidence. It distinguishes a genuine first launch
/// from loss of a previously persisted identity, which must never self-heal by
/// silently generating a new trust root.
protocol IdentityInitializationStore {
  var wasInitialized: Bool { get }
  func markInitialized()
}

private struct UserDefaultsIdentityInitializationStore: IdentityInitializationStore {
  var wasInitialized: Bool { IdentityManager.hasContainerEvidence }

  func markInitialized() {
    IdentityManager.markContainerInitialized()
  }
}

/// The app's ML-DSA-65 root key, kept as a 32-byte seed in a `ThisDeviceOnly`
/// Keychain item. pigeon-core binds to it, the relay mailbox address is its
/// hash, and the notification service extension signs relay challenges with it
/// while the phone is locked.
@Observable
final class IdentityManager {

  static let rootAccount = SharedMailboxConfig.rootSeedAccount
  /// Readable after the first unlock since boot, so a locked relaunch and the
  /// notification service extension can authenticate to the relay.
  static let rootAccessibility = KeychainAccessibility.afterFirstUnlock
  /// The Ed25519 root of an install from before post-quantum Pigeon. It is
  /// never read as key material: startup only checks that it exists, and the
  /// user's upgrade deletes it.
  static let classicalRootAccount = "identity.ed25519.private"
  private static let initializedKey = "pigeon.identity.initialized"

  static var hasContainerEvidence: Bool {
    UserDefaults.standard.bool(forKey: initializedKey)
  }

  static func storedIdentityExists() throws -> Bool {
    try KeychainStore(account: rootAccount).get() != nil
  }

  static func classicalIdentityExists() throws -> Bool {
    try KeychainStore(account: classicalRootAccount).get() != nil
  }

  static func markContainerInitialized() {
    UserDefaults.standard.set(true, forKey: initializedKey)
  }

  static func installRoot(seed: Data) throws {
    _ = try installRoot(seed: seed, store: KeychainStore(account: rootAccount))
  }

  static func deleteClassicalRoot() throws {
    try deleteClassicalRoot(store: KeychainStore(account: classicalRootAccount))
  }

  /// Writes `seed` as the root and reads it back. Every path that replaces the
  /// root (Clean Slate, a moved identity) goes through here.
  @discardableResult
  static func installRoot(seed: Data, store: any KeyStore) throws -> MLDSA65.PrivateKey {
    guard seed.count == 32,
      let key = try? MLDSA65.PrivateKey(seedRepresentation: seed, publicKey: nil)
    else { throw IdentityManagerError.invalidSeed }
    // Spooled envelopes are addressed to the root being replaced, so the new
    // one can never decrypt them. The extension acked each to its relay only
    // after spooling it, so the relay holds no copy and these are dropped on
    // purpose.
    try MailboxSpool.shared?.removeAll()
    try store.set(seed, accessibility: Self.rootAccessibility)
    guard try store.get() == seed else { throw IdentityManagerError.missingStoredIdentity }
    return key
  }

  static func deleteClassicalRoot(store: any KeyStore) throws {
    try store.delete()
    guard try store.get() == nil else { throw IdentityManagerError.missingStoredIdentity }
  }

  private let store: any KeyStore
  private var rootKey: MLDSA65.PrivateKey

  /// The ML-DSA-65 root public key (1,952 bytes).
  private(set) var publicKey: Data

  /// Secret: never log it or persist it outside the Keychain.
  var rootSeed: Data { rootKey.seedRepresentation }

  convenience init() throws {
    try self.init(creationPolicy: .allowCreation)
  }

  convenience init(creationPolicy: IdentityCreationPolicy) throws {
    try self.init(
      store: KeychainStore(account: IdentityManager.rootAccount),
      initializationStore: UserDefaultsIdentityInitializationStore(),
      creationPolicy: creationPolicy)
  }

  convenience init(store: any KeyStore) throws {
    try self.init(store: store, initializationStore: nil, creationPolicy: .allowCreation)
  }

  init(
    store: any KeyStore,
    initializationStore: (any IdentityInitializationStore)?,
    creationPolicy: IdentityCreationPolicy
  ) throws {
    self.store = store
    let key: MLDSA65.PrivateKey
    if let existing = try store.get() {
      guard existing.count == 32 else { throw IdentityManagerError.invalidSeed }
      key = try MLDSA65.PrivateKey(seedRepresentation: existing, publicKey: nil)
    } else {
      guard creationPolicy == .allowCreation, initializationStore?.wasInitialized != true else {
        throw IdentityManagerError.missingStoredIdentity
      }
      key = try MLDSA65.PrivateKey()
      try store.set(key.seedRepresentation, accessibility: Self.rootAccessibility)
    }
    self.rootKey = key
    self.publicKey = key.publicKey.rawRepresentation
    initializationStore?.markInitialized()
  }

  /// Must run while the device is unlocked: the Keychain item has to be
  /// readable to rewrite it.
  func applyKeychainAccessibility() throws {
    try store.setAccessibility(Self.rootAccessibility)
  }

  /// An ML-DSA-65 signature (3,309 bytes) with the empty context.
  func sign(_ data: Data) throws -> Data {
    try rootKey.signature(for: data)
  }

  func replaceIdentity(with seed: Data) throws {
    let replacement = try Self.installRoot(seed: seed, store: store)
    rootKey = replacement
    publicKey = replacement.publicKey.rawRepresentation
  }
}
