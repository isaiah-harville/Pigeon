import CryptoKit
import PigeonClientSDK
import XCTest

@testable import Pigeon

@MainActor
final class CleanSlateTests: XCTestCase {

  func testWipeAndTrustRootsRotateInOrder() throws {
    var events: [String] = []

    try CleanSlateExecutor.run(
      wipe: {
        events.append("wipe")
        return true
      },
      rotateIdentity: { events.append("identity") },
      rotateVault: { events.append("vault") })

    XCTAssertEqual(events, ["wipe", "identity", "vault"])
  }

  func testFailedWipePreventsIdentityRotation() {
    var rotated = false

    XCTAssertThrowsError(
      try CleanSlateExecutor.run(
        wipe: { false },
        rotateIdentity: { rotated = true },
        rotateVault: {}))

    XCTAssertFalse(rotated)
  }

  func testFailedIdentityRotationPreventsVaultRotation() {
    var vaultRotated = false

    XCTAssertThrowsError(
      try CleanSlateExecutor.run(
        wipe: { true },
        rotateIdentity: { throw CleanSlateTestError.injected },
        rotateVault: { vaultRotated = true })
    ) { error in
      guard case CleanSlateError.identityRotationFailed(CleanSlateTestError.injected) = error else {
        return XCTFail("unexpected \(error)")
      }
    }

    XCTAssertFalse(vaultRotated)
  }

  func testVaultRotationFailureIsExplicit() {
    XCTAssertThrowsError(
      try CleanSlateExecutor.run(
        wipe: { true },
        rotateIdentity: {},
        rotateVault: { throw CleanSlateTestError.injected })
    ) { error in
      guard case CleanSlateError.vaultRotationFailed(CleanSlateTestError.injected?) = error else {
        return XCTFail("unexpected \(error)")
      }
    }
  }

  func testPersistenceWipeRemovesEntireStoreFamily() throws {
    let url = FileManager.default.temporaryDirectory
      .appendingPathComponent("pigeon-clean-slate-\(UUID().uuidString).store")
    let key = SymmetricKey(size: .bits256)
    let store = EncryptedStore(key: key, url: url)
    let crypto = store.companion(suffix: ".crypto")
    let transaction = store.companion(suffix: ".transaction")
    let core = store.companion(suffix: CoreCheckpointStore.companionSuffix)
    defer {
      store.wipe()
      crypto.wipe()
      transaction.wipe()
      core.wipe()
    }
    let persistence = SessionPersistence()
    _ = try persistence.attach(store)
    XCTAssertTrue(store.save(PersistedState(myName: "Before")))
    XCTAssertTrue(crypto.save(["olm": "account"]))
    XCTAssertTrue(transaction.save(
      PersistedStateTransaction(bulk: PersistedState())))
    XCTAssertTrue(core.save(PersistedCoreCheckpoint(
      generation: 1,
      bytes: Data("core".utf8),
      sha256: Data(SHA256.hash(data: Data("core".utf8))))))

    XCTAssertTrue(persistence.wipeAll())

    XCTAssertNil(try store.load(PersistedState.self))
    XCTAssertNil(try crypto.load([String: String].self))
    XCTAssertNil(try transaction.load(PersistedStateTransaction.self))
    XCTAssertNil(try core.load(PersistedCoreCheckpoint.self))
  }

  func testPartialStoreFamilyWipeCanBeRetried() throws {
    let url = FileManager.default.temporaryDirectory
      .appendingPathComponent("pigeon-clean-slate-retry-\(UUID().uuidString).store")
    var failedOnce = false
    let io = EncryptedStoreIO(
      write: { try $0.write(to: $1, options: $2) },
      remove: { target in
        if target.lastPathComponent.hasSuffix(".crypto"), !failedOnce {
          failedOnce = true
          throw CocoaError(.fileWriteNoPermission)
        }
        try FileManager.default.removeItem(at: target)
      })
    let store = EncryptedStore(key: SymmetricKey(size: .bits256), url: url, io: io)
    let persistence = SessionPersistence()
    _ = try persistence.attach(store)
    XCTAssertTrue(store.save(PersistedState(myName: "Before")))
    XCTAssertTrue(store.companion(suffix: ".crypto").save(["olm": "account"]))

    XCTAssertFalse(persistence.wipeAll())
    XCTAssertTrue(persistence.wipeAll())

    XCTAssertFalse(FileManager.default.fileExists(atPath: url.path))
    XCTAssertFalse(FileManager.default.fileExists(atPath: url.path + ".crypto"))
  }

  func testSessionCleanSlateStopsTransportWipesStateAndRotatesPostQuantumKeys() async throws {
    let keyStore = CleanSlateKeyStore(seed: Data(repeating: 7, count: 32))
    let identity = try IdentityManager(store: keyStore)
    let manager = lockedSession(identity: identity, bus: TestBus())
    let oldIdentity = manager.identity.publicKey
    let mls = IdentityPurposeRequest(kind: .mls, groupId: Data())
    let url = FileManager.default.temporaryDirectory
      .appendingPathComponent("pigeon-clean-slate-manager-\(UUID().uuidString).store")
    let key = SymmetricKey(size: .bits256)
    let store = EncryptedStore(key: key, url: url)
    defer { wipeStoreFamily(store) }
    try await manager.attachStore(store)
    manager.setMyName("Before")
    let oldMLSKey = try CoreIdentityProvider(rootIdentity: identity).ensurePublicKey(purpose: mls)

    try await manager.prepareCleanSlate(
      identitySeed: Data(repeating: 8, count: 32), replaceVault: {})

    XCTAssertNil(manager.engine)
    XCTAssertNotEqual(manager.identity.publicKey, oldIdentity)
    XCTAssertEqual(manager.identity.publicKey.count, 1952)
    XCTAssertEqual(keyStore.seed, Data(repeating: 8, count: 32))
    let newMLSKey = try CoreIdentityProvider(rootIdentity: identity).ensurePublicKey(purpose: mls)
    XCTAssertEqual(newMLSKey.count, 1952)
    XCTAssertNotEqual(newMLSKey, oldMLSKey)
    XCTAssertNil(try store.load(PersistedState.self))
    XCTAssertNil(try store.companion(suffix: ".crypto").load([String: String].self))
  }

  func testSessionCleanSlateEmptiesTheNotificationSpool() async throws {
    let spool = try XCTUnwrap(EarlierSpool.shared, "the signed test host has the app group")
    let background = try XCTUnwrap(EngineBackground.shared)
    let identity = try IdentityManager(
      store: CleanSlateKeyStore(seed: Data(repeating: 5, count: 32)))
    let manager = lockedSession(identity: identity, bus: TestBus())
    manager.background = background
    let store = EncryptedStore(
      key: SymmetricKey(size: .bits256),
      url: FileManager.default.temporaryDirectory
        .appendingPathComponent("pigeon-clean-slate-spool-\(UUID().uuidString).store"))
    defer { wipeStoreFamily(store) }
    try await manager.attachStore(store)
    try fill(spool, ["ciphertext for the retired identity"])

    try await manager.prepareCleanSlate(
      identitySeed: Data(repeating: 6, count: 32), replaceVault: {})

    XCTAssertFalse(FileManager.default.fileExists(atPath: spool.directory.path))
    XCTAssertFalse(FileManager.default.fileExists(atPath: background.delivery.directory.path))
  }

  func testFailedSessionWipeLeavesTransportDisabledAndIdentityUnchanged() async throws {
    let keyStore = CleanSlateKeyStore(seed: Data(repeating: 9, count: 32))
    let identity = try IdentityManager(store: keyStore)
    let manager = lockedSession(identity: identity, bus: TestBus())
    let oldIdentity = manager.identity.publicKey
    let url = FileManager.default.temporaryDirectory
      .appendingPathComponent("pigeon-clean-slate-failure-\(UUID().uuidString).store")
    var failRemoval = false
    let io = EncryptedStoreIO(
      write: { try $0.write(to: $1, options: $2) },
      remove: { target in
        guard failRemoval else {
          try FileManager.default.removeItem(at: target)
          return
        }
        throw CocoaError(.fileWriteNoPermission)
      })
    let store = EncryptedStore(key: SymmetricKey(size: .bits256), url: url, io: io)
    try await manager.attachStore(store)
    manager.setMyName("Must trigger deletion")
    failRemoval = true

    do {
      try await manager.prepareCleanSlate(
        identitySeed: Data(repeating: 8, count: 32), replaceVault: {})
      XCTFail("Expected wipe failure")
    } catch {
      guard case CleanSlateError.wipeFailed = error else {
        return XCTFail("unexpected \(error)")
      }
    }

    XCTAssertNil(manager.engine)
    XCTAssertEqual(manager.identity.publicKey, oldIdentity)
  }

  func testRecoveryIntentPersistsUntilFinished() throws {
    let url = FileManager.default.temporaryDirectory
      .appendingPathComponent("pigeon-clean-slate-marker-\(UUID().uuidString)")
    defer { try? FileManager.default.removeItem(at: url) }
    let identityStage = CleanSlateStageStore()
    let vaultStage = CleanSlateStageStore()
    let recovery = CleanSlateRecovery(
      url: url, identityStage: identityStage, vaultStage: vaultStage)

    try recovery.begin()
    let targets = try recovery.targets()
    try recovery.begin()
    let resumedTargets = try recovery.targets()
    XCTAssertTrue(
      CleanSlateRecovery(
        url: url, identityStage: identityStage, vaultStage: vaultStage
      ).isPending)
    XCTAssertEqual(targets.identitySeed.count, 32)
    XCTAssertEqual(targets.vaultKey.count, 32)
    XCTAssertEqual(resumedTargets.identitySeed, targets.identitySeed)
    XCTAssertEqual(resumedTargets.vaultKey, targets.vaultKey)

    try recovery.finish()
    XCTAssertFalse(recovery.isPending)
    XCTAssertNil(try identityStage.get())
    XCTAssertNil(try vaultStage.get())
  }

  func testFailedStagingCleanupKeepsDurableRecoveryMarker() throws {
    let url = FileManager.default.temporaryDirectory
      .appendingPathComponent("pigeon-clean-slate-cleanup-\(UUID().uuidString)")
    defer { try? FileManager.default.removeItem(at: url) }
    let identityStage = CleanSlateStageStore()
    let vaultStage = CleanSlateStageStore()
    vaultStage.failDeleteOnCall = 2
    let recovery = CleanSlateRecovery(
      url: url, identityStage: identityStage, vaultStage: vaultStage)
    try recovery.begin()

    XCTAssertThrowsError(try recovery.finish())
    XCTAssertTrue(recovery.isPending)
    XCTAssertNotNil(try vaultStage.get())

    vaultStage.failDeleteOnCall = nil
    XCTAssertTrue(try recovery.finishCleanupIfNeeded())
    XCTAssertFalse(recovery.isPending)
    XCTAssertNil(try vaultStage.get())
  }
}

private enum CleanSlateTestError: Error {
  case injected
}

private final class CleanSlateStageStore: KeyStore {
  var data: Data?
  var failDeleteOnCall: Int?
  private var deleteCalls = 0

  func get() throws -> Data? { data }
  func set(_ data: Data, accessibility _: KeychainAccessibility) throws { self.data = data }
  func setAccessibility(_: KeychainAccessibility) throws {}
  func delete() throws {
    deleteCalls += 1
    if deleteCalls == failDeleteOnCall { throw CleanSlateTestError.injected }
    data = nil
  }
}

private final class CleanSlateKeyStore: KeyStore {
  var seed: Data

  init(seed: Data) {
    self.seed = seed
  }

  func get() throws -> Data? { seed }
  func set(_ data: Data, accessibility _: KeychainAccessibility) throws { seed = data }
  func setAccessibility(_: KeychainAccessibility) throws {}
  func delete() throws {}
}
