import CryptoKit
import Foundation
import PigeonClientSDK
import XCTest

@testable import Pigeon
@testable import PigeonFFI

/// Passes through to the app's store, and fails the one write that decides an
/// import, before or after it lands.
private final class FailingCheckpoints: CheckpointStore, @unchecked Sendable {
  enum Failure { case beforeWrite, afterWrite }
  let store: CoreCheckpointStore
  var failure: Failure?
  var isUnreadable = false

  init(_ store: CoreCheckpointStore) { self.store = store }

  func load() throws -> Checkpoint? {
    if isUnreadable { throw PlatformError.Unavailable }
    return try store.load()
  }

  func replace(expectedGeneration: UInt64, next: Checkpoint) throws {
    if failure == .beforeWrite { throw PlatformError.Unavailable }
    try store.replace(expectedGeneration: expectedGeneration, next: next)
    if failure == .afterWrite {
      isUnreadable = true
      throw PlatformError.Unavailable
    }
  }
}

@MainActor
final class EngineVaultTests: XCTestCase {
  private let key = SymmetricKey(size: .bits256)
  private var directory = URL(fileURLWithPath: "/")
  private var provider: CoreIdentityProvider!
  private var checkpoints: FailingCheckpoints!

  override func setUpWithError() throws {
    directory = FileManager.default.temporaryDirectory
      .appendingPathComponent("engine-\(UUID().uuidString)", isDirectory: true)
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    let seed = randomSeed()
    provider = CoreIdentityProvider(
      rootIdentity: try IdentityManager(store: InMemoryKeyStore(seed: seed)),
      storeFactory: SeededScopedKeyStores(seed: seed))
    checkpoints = FailingCheckpoints(CoreCheckpointStore(
      store: EncryptedStore(key: key, url: directory.appendingPathComponent("old"))))
  }

  override func tearDown() { try? FileManager.default.removeItem(at: directory) }

  private func engine(hadState: Bool = true) -> EngineVault {
    EngineVault(
      directory: directory.appendingPathComponent("engine", isDirectory: true), key: key,
      identity: provider, checkpoints: checkpoints,
      moved: EncryptedStore(key: key, url: directory.appendingPathComponent("moved")),
      hadState: hadState)
  }

  private func writeOldState() throws {
    _ = try PigeonCoreClient(identity: provider, store: checkpoints)
      .run("create-checkpoint-v1", .acknowledgeEffects(.init()))
  }

  private var state: AppState {
    AppState(
      EngineImportSource(
        name: "Alice", relays: [], dropped: DroppedRelays(), contacts: [], blocked: [],
        groupFormerRelays: [],
        ownMemberID: Data()),
      now: Date())
  }

  func testAFreshInstallCreatesAndThenOpens() throws {
    XCTAssertEqual(try engine(hadState: false).nextStep(), .create)
    try engine(hadState: false).create(name: "Alice", relays: []).close()
    XCTAssertEqual(try engine().nextStep(), .open)
    try engine().open().close()
  }

  func testAnInstallWhoseStateIsGoneIsNeverStartedOver() {
    XCTAssertThrowsError(try engine().nextStep()) { error in
      XCTAssertEqual(error as? EngineVaultError, .stateMissing)
    }
  }

  func testAnUnreadableOldStoreIsNotTakenForAFreshInstall() throws {
    checkpoints.isUnreadable = true
    XCTAssertThrowsError(try engine(hadState: false).nextStep())
  }

  func testTheImportKeepsTheIdentityAndEndsTheOldCore() throws {
    try writeOldState()
    XCTAssertEqual(try engine().nextStep(), .importApp)
    let client = try engine().importApp(state)
    XCTAssertEqual(
      client.memberId(),
      MemberID.of(
        rootKey: try provider.ensurePublicKey(
          purpose: IdentityPurposeRequest(kind: .root, groupId: Data())))?.hexEncoded)
    client.close()
    XCTAssertEqual(try engine().nextStep(), .open)
    XCTAssertThrowsError(try PigeonCoreClient(identity: provider, store: checkpoints))
  }

  func testAnEventTheOldCoreStillHeldComesFromTheEngine() throws {
    let core = try PigeonCoreClient(identity: provider, store: checkpoints)
    var create = Pigeon_Wire_V1_CreateGroup()
    create.name = "Birds"
    create.relayURL = "wss://group.invalid/ws"
    create.coordinatorPublicKey = try MLDSA65.PrivateKey().publicKey.rawRepresentation
    _ = try core.run("create-group", .createGroup(create))
    let group = try XCTUnwrap(try core.state().groups.first)
    let pending = try core.state().pendingEvents.map(\.eventID)
    XCTAssertEqual(pending.count, 1)

    let client = try engine().importApp(state)
    defer { client.close() }
    try client.useHistory(option: .thisDevice)
    let event = try XCTUnwrap(client.nextEvent())

    XCTAssertEqual(event.id, pending.first)
    guard case .groupCreated(let id, let name, _) = event.body else { return XCTFail("\(event)") }
    XCTAssertEqual(id, group.groupID.hexEncoded)
    XCTAssertEqual(name, "Birds")
  }

  func testAnImportThatFailsBeforeTheDecidingWriteLeavesTheOldStateUsable() throws {
    try writeOldState()
    let before = try checkpoints.load()
    checkpoints.failure = .beforeWrite
    XCTAssertThrowsError(try engine().importApp(state))
    XCTAssertEqual(try checkpoints.load(), before)

    checkpoints.failure = nil
    XCTAssertEqual(try engine().nextStep(), .importApp)
    try engine().importApp(state).close()
    XCTAssertEqual(try engine().nextStep(), .open)
  }

  func testAnImportCutShortAfterTheDecidingWriteIsFinishedByTheNextOne() throws {
    try writeOldState()
    checkpoints.failure = .afterWrite
    XCTAssertThrowsError(try engine().importApp(state))

    checkpoints.failure = nil
    checkpoints.isUnreadable = false
    XCTAssertThrowsError(try PigeonCoreClient(identity: provider, store: checkpoints))
    XCTAssertEqual(try engine().nextStep(), .importApp)
    try engine().importApp(state).close()
    XCTAssertEqual(try engine().nextStep(), .open)
  }

  func testAMovedPhonesStateIsImportedOnceAndThenGone() throws {
    let source = try EngineVault(
      directory: directory.appendingPathComponent("source", isDirectory: true), key: key,
      identity: provider, checkpoints: checkpoints,
      moved: EncryptedStore(key: key, url: directory.appendingPathComponent("none")),
      hadState: false
    ).create(name: "Alice", relays: [])
    let member = source.memberId()
    let moved = EncryptedStore(key: key, url: directory.appendingPathComponent("moved"))
    XCTAssertTrue(moved.save(MovedEngineState(state: try source.exportState())))
    source.close()

    XCTAssertEqual(try engine().nextStep(), .importMoved)
    let client = try engine().importMoved()
    XCTAssertEqual(client.memberId(), member)
    client.close()
    XCTAssertNil(try moved.load(MovedEngineState.self))
    XCTAssertEqual(try engine().nextStep(), .open)
  }

  func testAnImportedVaultThatIsLostIsReportedAndNotReplaced() throws {
    try writeOldState()
    try engine().importApp(state).close()
    try FileManager.default.removeItem(at: directory.appendingPathComponent("engine"))
    XCTAssertEqual(try engine().nextStep(), .importApp)
    XCTAssertThrowsError(try engine().importApp(state))
  }
}
