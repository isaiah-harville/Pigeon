import CryptoKit
import Foundation

enum IdentityManagerError: Error, Equatable {
  case missingStoredIdentity
  /// The device has a classical identity but no ML-DSA-65 root. One is never
  /// derived from the Ed25519 seed or created without the user's consent.
  case missingPostQuantumIdentity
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

/// The app's long-term root keys, each in its own `ThisDeviceOnly` Keychain
/// item. The Ed25519 key is the relay mailbox address, the contact-card signer,
/// and the safety-number root; keeping its seed in the Keychain lets locked-time
/// work (the relay-auth signature and the public id) run through CryptoKit. The
/// ML-DSA-65 key is the root pigeon-core signs with. A fresh install creates
/// both; an existing install never gets an ML-DSA root implicitly.
@Observable
final class IdentityManager {

  private static let identityAccount = SharedMailboxConfig.identityAccount
  static let postQuantumIdentityAccount = "identity.root.mldsa65.seed"
  private static let initializedKey = "pigeon.identity.initialized"

  static var hasContainerEvidence: Bool {
    UserDefaults.standard.bool(forKey: initializedKey)
  }

  static func storedIdentityExists() throws -> Bool {
    try KeychainStore(account: identityAccount).get() != nil
  }

  static func markContainerInitialized() {
    UserDefaults.standard.set(true, forKey: initializedKey)
  }

  private let store: any KeyStore
  private let postQuantumStore: any KeyStore
  private var privateKey: Curve25519.Signing.PrivateKey
  private var postQuantumKey: MLDSA65.PrivateKey?

  var publicKey: IdentityPublicKey {
    IdentityPublicKey(signingKey: privateKey.publicKey)
  }

  /// Secret: never log it or persist it outside the Keychain.
  var identitySeed: Data { privateKey.rawRepresentation }

  convenience init() throws {
    try self.init(creationPolicy: .allowCreation)
  }

  convenience init(creationPolicy: IdentityCreationPolicy) throws {
    try self.init(
      store: KeychainStore(account: IdentityManager.identityAccount),
      postQuantumStore: KeychainStore(account: IdentityManager.postQuantumIdentityAccount),
      initializationStore: UserDefaultsIdentityInitializationStore(),
      creationPolicy: creationPolicy)
  }

  convenience init(store: any KeyStore, postQuantumStore: any KeyStore) throws {
    try self.init(
      store: store, postQuantumStore: postQuantumStore, initializationStore: nil,
      creationPolicy: .allowCreation)
  }

  convenience init(
    store: any KeyStore, postQuantumStore: any KeyStore,
    initializationStore: (any IdentityInitializationStore)?
  ) throws {
    try self.init(
      store: store, postQuantumStore: postQuantumStore,
      initializationStore: initializationStore, creationPolicy: .allowCreation)
  }

  init(
    store: any KeyStore, postQuantumStore: any KeyStore,
    initializationStore: (any IdentityInitializationStore)?,
    creationPolicy: IdentityCreationPolicy
  ) throws {
    self.store = store
    self.postQuantumStore = postQuantumStore

    let accessibility = BackgroundDelivery.accessibility

    if let existing = try store.get() {
      self.privateKey = try Curve25519.Signing.PrivateKey(rawRepresentation: existing)
      self.postQuantumKey = try postQuantumStore.get().map { seed in
        try MLDSA65.PrivateKey(seedRepresentation: seed, publicKey: nil)
      }
      initializationStore?.markInitialized()
    } else {
      guard creationPolicy == .allowCreation, initializationStore?.wasInitialized != true else {
        throw IdentityManagerError.missingStoredIdentity
      }
      let fresh = Curve25519.Signing.PrivateKey()
      let freshPostQuantum = try MLDSA65.PrivateKey()
      try postQuantumStore.set(freshPostQuantum.seedRepresentation, accessibility: accessibility)
      try store.set(fresh.rawRepresentation, accessibility: accessibility)
      self.privateKey = fresh
      self.postQuantumKey = freshPostQuantum
      initializationStore?.markInitialized()
    }
  }

  /// Must run while the device is unlocked: the Keychain items have to be
  /// readable to rewrite them.
  func applyKeychainAccessibility(_ accessibility: KeychainAccessibility) throws {
    try store.setAccessibility(accessibility)
    if postQuantumKey != nil {
      try postQuantumStore.setAccessibility(accessibility)
    }
  }

  func sign(_ data: Data) throws -> Data {
    try privateKey.signature(for: data)
  }

  /// The ML-DSA-65 root public key (1,952 bytes) pigeon-core binds to.
  func postQuantumPublicKey() throws -> Data {
    try requirePostQuantumKey().publicKey.rawRepresentation
  }

  /// An ML-DSA-65 signature (3,309 bytes) with the empty context.
  func postQuantumSign(_ data: Data) throws -> Data {
    try requirePostQuantumKey().signature(for: data)
  }

  func replaceIdentity(with seed: Data) throws {
    let replacement = try Curve25519.Signing.PrivateKey(rawRepresentation: seed)
    try store.set(seed, accessibility: BackgroundDelivery.accessibility)
    guard try store.get() == seed else { throw IdentityManagerError.missingStoredIdentity }
    self.privateKey = replacement
  }

  private func requirePostQuantumKey() throws -> MLDSA65.PrivateKey {
    guard let postQuantumKey else { throw IdentityManagerError.missingPostQuantumIdentity }
    return postQuantumKey
  }
}
