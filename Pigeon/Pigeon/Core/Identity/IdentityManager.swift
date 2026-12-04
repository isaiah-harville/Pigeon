import CryptoKit
import Foundation

enum IdentityManagerError: Error, Equatable {
  case missingStoredIdentity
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

/// The Ed25519 identity key is the only long-term key the app manages directly.
/// The Olm account lives in pigeon-core's checkpoint, which needs the unlocked
/// vault. Keeping the Ed25519 seed in the Keychain lets locked-time work (the
/// relay-auth signature and the public id) run through CryptoKit.
///
/// Curve25519 (rather than Secure Enclave's P-256) is deliberate: it is the
/// curve the Olm stack requires, and the same 32-byte seed yields the same
/// Ed25519 keys in CryptoKit here and in `ed25519-dalek` inside pigeon-core, so
/// the identity (and safety number) is byte-stable across that boundary.
@Observable
final class IdentityManager {

  private static let identityAccount = "identity.ed25519.private"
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
  private var privateKey: Curve25519.Signing.PrivateKey

  var publicKey: IdentityPublicKey {
    IdentityPublicKey(signingKey: privateKey.publicKey)
  }

  /// Secret: never log it or persist it outside the Keychain.
  var identitySeed: Data { privateKey.rawRepresentation }

  convenience init() throws {
    try self.init(
      store: KeychainStore(account: IdentityManager.identityAccount),
      initializationStore: UserDefaultsIdentityInitializationStore(),
      creationPolicy: .allowCreation)
  }

  convenience init(creationPolicy: IdentityCreationPolicy) throws {
    try self.init(
      store: KeychainStore(account: IdentityManager.identityAccount),
      initializationStore: UserDefaultsIdentityInitializationStore(),
      creationPolicy: creationPolicy)
  }

  convenience init(store: any KeyStore) throws {
    try self.init(store: store, initializationStore: nil, creationPolicy: .allowCreation)
  }

  convenience init(
    store: any KeyStore, initializationStore: (any IdentityInitializationStore)?
  ) throws {
    try self.init(
      store: store, initializationStore: initializationStore,
      creationPolicy: .allowCreation)
  }

  init(
    store: any KeyStore, initializationStore: (any IdentityInitializationStore)?,
    creationPolicy: IdentityCreationPolicy
  ) throws {
    self.store = store

    let accessibility = BackgroundDelivery.accessibility

    if let existing = try store.get() {
      self.privateKey = try Curve25519.Signing.PrivateKey(rawRepresentation: existing)
      initializationStore?.markInitialized()
    } else {
      guard creationPolicy == .allowCreation, initializationStore?.wasInitialized != true else {
        throw IdentityManagerError.missingStoredIdentity
      }
      let fresh = Curve25519.Signing.PrivateKey()
      try store.set(fresh.rawRepresentation, accessibility: accessibility)
      self.privateKey = fresh
      initializationStore?.markInitialized()
    }
  }

  /// Must run while the device is unlocked: the Keychain item has to be readable
  /// to rewrite it.
  func applyKeychainAccessibility(_ accessibility: KeychainAccessibility) throws {
    try store.setAccessibility(accessibility)
  }

  func sign(_ data: Data) throws -> Data {
    try privateKey.signature(for: data)
  }

  func resetIdentity() throws {
    let fresh = Curve25519.Signing.PrivateKey()
    try replaceIdentity(with: fresh.rawRepresentation)
  }

  func replaceIdentity(with seed: Data) throws {
    let replacement = try Curve25519.Signing.PrivateKey(rawRepresentation: seed)
    try store.set(seed, accessibility: BackgroundDelivery.accessibility)
    guard try store.get() == seed else { throw IdentityManagerError.missingStoredIdentity }
    self.privateKey = replacement
  }
}
