import CryptoKit
import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

private final class MemoryScopedKeyStore: KeyStore {
  private enum StoreError: Error {
    case unavailable
  }

  var data: Data?
  var isUnavailable = false
  var accessibility: KeychainAccessibility?

  func get() throws -> Data? {
    guard !isUnavailable else { throw StoreError.unavailable }
    return data
  }

  func set(_ data: Data, accessibility: KeychainAccessibility) throws {
    guard !isUnavailable else { throw StoreError.unavailable }
    self.data = data
    self.accessibility = accessibility
  }

  func setAccessibility(_ accessibility: KeychainAccessibility) throws {
    guard !isUnavailable else { throw StoreError.unavailable }
    self.accessibility = accessibility
  }

  func delete() throws {
    guard !isUnavailable else { throw StoreError.unavailable }
    data = nil
  }
}

private final class MemoryScopedKeyStoreFactory: IdentityKeyStoreFactory {
  private var stores: [String: MemoryScopedKeyStore] = [:]

  func makeStore(account: String) -> any KeyStore {
    if let store = stores[account] { return store }
    let store = MemoryScopedKeyStore()
    stores[account] = store
    return store
  }

  func store(account: String) -> MemoryScopedKeyStore? {
    stores[account]
  }
}

final class CoreIdentityProviderTests: XCTestCase {

  func testScopedKeyCleanupSelectsOnlyCorePurposeKeys() {
    XCTAssertTrue(CoreIdentityProvider.isScopedIdentityAccount("identity.mls.ed25519.private"))
    XCTAssertTrue(CoreIdentityProvider.isScopedIdentityAccount("identity.mls.mldsa65.seed"))
    XCTAssertTrue(
      CoreIdentityProvider.isScopedIdentityAccount(
        "identity.group.abcdef.capability.ed25519.private"))
    XCTAssertTrue(
      CoreIdentityProvider.isScopedIdentityAccount(
        "identity.group.abcdef.recovery.ed25519.private"))
    XCTAssertTrue(
      CoreIdentityProvider.isScopedIdentityAccount(
        "identity.group.abcdef.capability.mldsa65.seed"))
    XCTAssertTrue(
      CoreIdentityProvider.isScopedIdentityAccount(
        "identity.group.abcdef.recovery.mldsa65.seed"))
    XCTAssertFalse(
      CoreIdentityProvider.isScopedIdentityAccount("identity.ed25519.private"))
    XCTAssertFalse(
      CoreIdentityProvider.isScopedIdentityAccount(IdentityManager.postQuantumIdentityAccount))
    XCTAssertFalse(
      CoreIdentityProvider.isScopedIdentityAccount("clean-slate.identity.target"))
  }
  private func request(_ kind: IdentityPurposeKind, group: UInt8? = nil)
    -> IdentityPurposeRequest
  {
    IdentityPurposeRequest(
      kind: kind,
      groupId: group.map { Data(repeating: $0, count: 32) } ?? Data())
  }

  func testPurposeKeysAreStableAndCryptographicallySeparated() throws {
    let root = try IdentityManager(
      store: InMemoryKeyStore(seed: Data(repeating: 1, count: 32)),
      postQuantumStore: InMemoryKeyStore(seed: Data(repeating: 1, count: 32)))
    let factory = MemoryScopedKeyStoreFactory()
    let provider = CoreIdentityProvider(rootIdentity: root, storeFactory: factory)

    let rootKey = try provider.ensurePublicKey(purpose: request(.root))
    let relayKey = try provider.ensurePublicKey(purpose: request(.relay))
    let mlsKey = try provider.ensurePublicKey(purpose: request(.mls))
    let capabilityA = try provider.ensurePublicKey(
      purpose: request(.groupCapability, group: 2))
    let capabilityB = try provider.ensurePublicKey(
      purpose: request(.groupCapability, group: 3))
    let recoveryA = try provider.ensurePublicKey(purpose: request(.groupRecovery, group: 2))

    XCTAssertEqual(rootKey, try root.postQuantumPublicKey())
    XCTAssertEqual(rootKey.count, 1952)
    XCTAssertEqual(relayKey, rootKey)
    XCTAssertEqual(mlsKey.count, 1952)
    XCTAssertNotEqual(mlsKey, rootKey)
    XCTAssertEqual(capabilityA.count, 1952)
    XCTAssertEqual(recoveryA.count, 1952)
    XCTAssertNotEqual(capabilityA, capabilityB)
    XCTAssertNotEqual(capabilityA, recoveryA)

    let restored = CoreIdentityProvider(rootIdentity: root, storeFactory: factory)
    XCTAssertEqual(
      try restored.ensurePublicKey(purpose: request(.mls)),
      mlsKey)
    XCTAssertEqual(
      try restored.ensurePublicKey(purpose: request(.groupCapability, group: 2)),
      capabilityA)
  }

  func testScopedKeysUseUnlockedOnlyKeychainAccessibility() throws {
    let root = try IdentityManager(
      store: InMemoryKeyStore(seed: Data(repeating: 7, count: 32)),
      postQuantumStore: InMemoryKeyStore(seed: Data(repeating: 7, count: 32)))
    let factory = MemoryScopedKeyStoreFactory()
    let provider = CoreIdentityProvider(rootIdentity: root, storeFactory: factory)

    _ = try provider.ensurePublicKey(purpose: request(.mls))
    _ = try provider.ensurePublicKey(purpose: request(.groupCapability, group: 2))
    _ = try provider.ensurePublicKey(purpose: request(.groupRecovery, group: 2))

    XCTAssertEqual(
      factory.store(account: "identity.mls.mldsa65.seed")?.accessibility,
      .whenUnlocked)
    let group = String(repeating: "02", count: 32)
    XCTAssertEqual(
      factory.store(account: "identity.group.\(group).capability.mldsa65.seed")?.accessibility,
      .whenUnlocked)
    XCTAssertEqual(
      factory.store(account: "identity.group.\(group).recovery.mldsa65.seed")?.accessibility,
      .whenUnlocked)
  }

  func testPreloadedScopedKeysStillSignAfterTheKeychainLocks() throws {
    let root = try IdentityManager(
      store: InMemoryKeyStore(seed: Data(repeating: 8, count: 32)),
      postQuantumStore: InMemoryKeyStore(seed: Data(repeating: 8, count: 32)))
    let factory = MemoryScopedKeyStoreFactory()
    let purpose = request(.groupCapability, group: 9)
    let expected = try CoreIdentityProvider(rootIdentity: root, storeFactory: factory)
      .ensurePublicKey(purpose: purpose)

    let relaunched = CoreIdentityProvider(rootIdentity: root, storeFactory: factory)
    relaunched.preloadScopedKeys(groupIDs: [Data(repeating: 9, count: 32), Data([1])])
    let group = String(repeating: "09", count: 32)
    factory.store(account: "identity.group.\(group).capability.mldsa65.seed")?
      .isUnavailable = true

    XCTAssertEqual(try relaunched.ensurePublicKey(purpose: purpose), expected)
    XCTAssertNil(
      factory.store(account: "identity.group.\(group).recovery.mldsa65.seed")?.data,
      "preloading never generates a key")
    XCTAssertEqual(
      factory.store(account: "identity.group.\(group).capability.mldsa65.seed")?
        .accessibility, .whenUnlocked)
  }

  func testSignaturesVerifyUnderTheRequestedPurposeOnly() throws {
    let root = try IdentityManager(
      store: InMemoryKeyStore(seed: Data(repeating: 4, count: 32)),
      postQuantumStore: InMemoryKeyStore(seed: Data(repeating: 4, count: 32)))
    let provider = CoreIdentityProvider(
      rootIdentity: root, storeFactory: MemoryScopedKeyStoreFactory())
    let purpose = request(.groupCapability, group: 5)
    let message = Data("authenticated group control".utf8)
    let publicKey = try MLDSA65.PublicKey(
      rawRepresentation: provider.ensurePublicKey(purpose: purpose))
    let signature = try provider.sign(purpose: purpose, message: message)
    let rootKey = try MLDSA65.PublicKey(
      rawRepresentation: provider.ensurePublicKey(purpose: request(.root)))
    let rootSignature = try provider.sign(purpose: request(.root), message: message)

    XCTAssertEqual(signature.count, 3309)
    XCTAssertTrue(publicKey.isValidSignature(signature, for: message))
    XCTAssertFalse(rootKey.isValidSignature(signature, for: message))
    XCTAssertTrue(rootKey.isValidSignature(rootSignature, for: message))
    XCTAssertFalse(publicKey.isValidSignature(rootSignature, for: message))
  }

  func testClassicalRootIsNeverReinterpretedAsThePostQuantumRoot() throws {
    let classicalSeed = Data(repeating: 11, count: 32)
    let root = try IdentityManager(
      store: InMemoryKeyStore(seed: classicalSeed),
      postQuantumStore: InMemoryKeyStore(seed: nil))
    let factory = MemoryScopedKeyStoreFactory()
    let provider = CoreIdentityProvider(rootIdentity: root, storeFactory: factory)

    for kind in [IdentityPurposeKind.root, .relay] {
      XCTAssertThrowsError(try provider.ensurePublicKey(purpose: request(kind))) { error in
        XCTAssertEqual(error as? PlatformError, .Unavailable)
      }
      XCTAssertThrowsError(try provider.sign(purpose: request(kind), message: Data([1])))
    }
    XCTAssertEqual(root.identitySeed, classicalSeed)
    XCTAssertEqual(try provider.ensurePublicKey(purpose: request(.mls)).count, 1952)
  }

  func testLegacyEd25519MLSSeedIsLeftInPlaceAndNotReadAsMLDSA() throws {
    let root = try IdentityManager(
      store: InMemoryKeyStore(seed: Data(repeating: 14, count: 32)),
      postQuantumStore: InMemoryKeyStore(seed: Data(repeating: 15, count: 32)))
    let factory = MemoryScopedKeyStoreFactory()
    let legacySeed = Curve25519.Signing.PrivateKey().rawRepresentation
    let legacy = factory.makeStore(account: "identity.mls.ed25519.private")
    try legacy.set(legacySeed, accessibility: .whenUnlocked)
    let provider = CoreIdentityProvider(rootIdentity: root, storeFactory: factory)

    let key = try provider.ensurePublicKey(purpose: request(.mls))
    let message = Data("pigeon.test.mls".utf8)
    let signature = try provider.sign(purpose: request(.mls), message: message)

    XCTAssertEqual(key.count, 1952)
    XCTAssertTrue(
      try MLDSA65.PublicKey(rawRepresentation: key).isValidSignature(signature, for: message))
    XCTAssertEqual(try legacy.get(), legacySeed)
    let stored = try XCTUnwrap(factory.store(account: "identity.mls.mldsa65.seed")?.data)
    XCTAssertNotEqual(stored, legacySeed)
  }

  func testLegacyEd25519GroupSeedIsLeftInPlaceAndNotReadAsMLDSA() throws {
    let root = try IdentityManager(
      store: InMemoryKeyStore(seed: Data(repeating: 12, count: 32)),
      postQuantumStore: InMemoryKeyStore(seed: Data(repeating: 13, count: 32)))
    let factory = MemoryScopedKeyStoreFactory()
    let group = String(repeating: "05", count: 32)
    let legacySeed = Curve25519.Signing.PrivateKey().rawRepresentation
    let legacy = factory.makeStore(account: "identity.group.\(group).capability.ed25519.private")
    try legacy.set(legacySeed, accessibility: .whenUnlocked)
    let provider = CoreIdentityProvider(rootIdentity: root, storeFactory: factory)

    let key = try provider.ensurePublicKey(purpose: request(.groupCapability, group: 5))

    XCTAssertEqual(key.count, 1952)
    XCTAssertEqual(try legacy.get(), legacySeed)
    let stored = try XCTUnwrap(
      factory.store(account: "identity.group.\(group).capability.mldsa65.seed")?.data)
    XCTAssertNotEqual(stored, legacySeed)
  }

  func testGroupScopedPurposesRequireAnExactGroupID() throws {
    let root = try IdentityManager(
      store: InMemoryKeyStore(seed: Data(repeating: 6, count: 32)),
      postQuantumStore: InMemoryKeyStore(seed: Data(repeating: 6, count: 32)))
    let provider = CoreIdentityProvider(
      rootIdentity: root, storeFactory: MemoryScopedKeyStoreFactory())

    XCTAssertThrowsError(
      try provider.ensurePublicKey(
        purpose: IdentityPurposeRequest(kind: .groupRecovery, groupId: Data([1]))))
  }
}
