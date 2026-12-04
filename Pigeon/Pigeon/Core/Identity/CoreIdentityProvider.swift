//  Platform-backed identity implementation for pigeon-core. Private keys stay
//  in ThisDeviceOnly Keychain slots and only public-key/sign operations cross
//  the FFI boundary. Root, relay, group capability, and group recovery keys
//  are ML-DSA-65; the MLS key stays Ed25519 for ciphersuite 0x0001.

import CryptoKit
import Foundation
import PigeonFFI
import Security

protocol IdentityKeyStoreFactory {
  func makeStore(account: String) -> any KeyStore
}

private struct KeychainIdentityKeyStoreFactory: IdentityKeyStoreFactory {
  func makeStore(account: String) -> any KeyStore {
    KeychainStore(account: account)
  }
}

final class CoreIdentityProvider: PlatformIdentity, @unchecked Sendable {
  private static let mlsAccount = "identity.mls.ed25519.private"

  static func isScopedIdentityAccount(_ account: String) -> Bool {
    account == mlsAccount
      || (account.hasPrefix("identity.group.")
        && (account.hasSuffix(".capability.ed25519.private")
          || account.hasSuffix(".recovery.ed25519.private")
          || account.hasSuffix(".capability.mldsa65.seed")
          || account.hasSuffix(".recovery.mldsa65.seed")))
  }

  /// Removes purpose-scoped keys when the matching core checkpoint is erased.
  /// A reset must never leave old group signing material in the Keychain.
  static func deleteStoredScopedKeys() throws {
    for account in try storedScopedAccounts() {
      try KeychainStore(account: account).delete()
    }
  }

  static func exportStoredScopedKeys() throws -> [String: Data] {
    var seeds: [String: Data] = [:]
    for account in try storedScopedAccounts() {
      guard let seed = try KeychainStore(account: account).get(), seed.count == 32 else {
        throw PlatformError.InvalidOutput
      }
      seeds[account] = seed
    }
    return seeds
  }

  private static func storedScopedAccounts() throws -> [String] {
    let query: [String: Any] = [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: KeychainStore.service,
      kSecReturnAttributes as String: true,
      kSecMatchLimit as String: kSecMatchLimitAll,
    ]
    var result: CFTypeRef?
    let status = SecItemCopyMatching(query as CFDictionary, &result)
    if status == errSecItemNotFound { return [] }
    guard status == errSecSuccess, let items = result as? [[String: Any]] else {
      throw KeychainError.unexpectedStatus(status)
    }
    return items.compactMap { item in
      guard let account = item[kSecAttrAccount as String] as? String,
        isScopedIdentityAccount(account)
      else { return nil }
      return account
    }.sorted()
  }

  private let rootIdentity: IdentityManager
  private let storeFactory: any IdentityKeyStoreFactory
  private let lock = NSLock()
  private var mlsKey: Curve25519.Signing.PrivateKey?
  private var groupKeys: [String: MLDSA65.PrivateKey] = [:]

  convenience init(rootIdentity: IdentityManager) {
    self.init(rootIdentity: rootIdentity, storeFactory: KeychainIdentityKeyStoreFactory())
  }

  init(rootIdentity: IdentityManager, storeFactory: any IdentityKeyStoreFactory) {
    self.rootIdentity = rootIdentity
    self.storeFactory = storeFactory
  }

  func ensurePublicKey(purpose: IdentityPurposeRequest) throws -> Data {
    switch purpose.kind {
    case .root, .relay:
      guard purpose.groupId.isEmpty else { throw PlatformError.InvalidOutput }
      return try rootOperation { try rootIdentity.postQuantumPublicKey() }
    case .mls:
      guard purpose.groupId.isEmpty else { throw PlatformError.InvalidOutput }
      return try mlsSigningKey().publicKey.rawRepresentation
    case .groupCapability, .groupRecovery:
      return try groupKey(for: purpose).publicKey.rawRepresentation
    }
  }

  func sign(purpose: IdentityPurposeRequest, message: Data) throws -> Data {
    switch purpose.kind {
    case .root, .relay:
      guard purpose.groupId.isEmpty else { throw PlatformError.InvalidOutput }
      return try rootOperation { try rootIdentity.postQuantumSign(message) }
    case .mls:
      guard purpose.groupId.isEmpty else { throw PlatformError.InvalidOutput }
      return try mlsSigningKey().signature(for: message)
    case .groupCapability, .groupRecovery:
      let key = try groupKey(for: purpose)
      do {
        return try key.signature(for: message)
      } catch {
        throw PlatformError.SigningFailed
      }
    }
  }

  /// Loads already-stored scoped keys for `groupIDs` (and the MLS key) into
  /// memory while the device is unlocked, so a session that keeps running
  /// after the screen locks can still sign for its groups. The keys stay
  /// `whenUnlocked` at rest; this never generates a key.
  func preloadScopedKeys(groupIDs: [Data]) {
    lock.withLock {
      if mlsKey == nil {
        mlsKey = storedSeed(account: Self.mlsAccount).flatMap { seed in
          try? Curve25519.Signing.PrivateKey(rawRepresentation: seed)
        }
      }
      for groupID in groupIDs where groupID.count == 32 {
        for suffix in ["capability", "recovery"] {
          let account = Self.groupAccount(groupID, suffix: suffix)
          guard groupKeys[account] == nil,
            let seed = storedSeed(account: account),
            let key = try? MLDSA65.PrivateKey(seedRepresentation: seed, publicKey: nil)
          else { continue }
          groupKeys[account] = key
        }
      }
    }
  }

  private static func groupAccount(_ groupID: Data, suffix: String) -> String {
    "identity.group.\(groupID.hexEncoded).\(suffix).mldsa65.seed"
  }

  private func rootOperation(_ operation: () throws -> Data) throws -> Data {
    try lock.withLock {
      do {
        return try operation()
      } catch IdentityManagerError.missingPostQuantumIdentity {
        throw PlatformError.Unavailable
      } catch {
        throw PlatformError.SigningFailed
      }
    }
  }

  private func mlsSigningKey() throws -> Curve25519.Signing.PrivateKey {
    try lock.withLock {
      if let mlsKey { return mlsKey }
      let key = try loadOrGenerate(
        account: Self.mlsAccount,
        decode: { try Curve25519.Signing.PrivateKey(rawRepresentation: $0) },
        generate: {
          let key = Curve25519.Signing.PrivateKey()
          return (key, key.rawRepresentation)
        })
      mlsKey = key
      return key
    }
  }

  private func groupKey(for purpose: IdentityPurposeRequest) throws -> MLDSA65.PrivateKey {
    guard purpose.groupId.count == 32 else { throw PlatformError.InvalidOutput }
    let suffix = purpose.kind == .groupCapability ? "capability" : "recovery"
    let account = Self.groupAccount(purpose.groupId, suffix: suffix)
    return try lock.withLock {
      if let existing = groupKeys[account] { return existing }
      let key = try loadOrGenerate(
        account: account,
        decode: { try MLDSA65.PrivateKey(seedRepresentation: $0, publicKey: nil) },
        generate: {
          let key = try MLDSA65.PrivateKey()
          return (key, key.seedRepresentation)
        })
      groupKeys[account] = key
      return key
    }
  }

  /// Reads the 32-byte seed in `account`, or creates and stores one. Ed25519
  /// and ML-DSA-65 seeds are both 32 bytes, so each account name fixes its
  /// algorithm and one is never read as the other.
  private func loadOrGenerate<Key>(
    account: String,
    decode: (Data) throws -> Key,
    generate: () throws -> (Key, Data)
  ) throws -> Key {
    let store = storeFactory.makeStore(account: account)
    do {
      if let stored = try store.get() {
        guard stored.count == 32 else { throw PlatformError.InvalidOutput }
        try store.setAccessibility(.whenUnlocked)
        return try decode(stored)
      }
      let (key, seed) = try generate()
      try store.set(seed, accessibility: .whenUnlocked)
      guard try store.get() == seed else { throw PlatformError.Unavailable }
      return key
    } catch let error as PlatformError {
      throw error
    } catch {
      throw PlatformError.Unavailable
    }
  }

  private func storedSeed(account: String) -> Data? {
    let store = storeFactory.makeStore(account: account)
    guard let stored = try? store.get(), stored.count == 32,
      (try? store.setAccessibility(.whenUnlocked)) != nil
    else { return nil }
    return stored
  }
}
