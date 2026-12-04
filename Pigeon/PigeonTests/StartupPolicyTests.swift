import CryptoKit
import PigeonFFI
import XCTest

@testable import Pigeon

@MainActor
final class StartupPolicyTests: XCTestCase {

  func testSurvivingIdentityWithoutContainerEvidenceRequiresExplicitRecovery() {
    XCTAssertEqual(
      StartupPolicy.installationState(
        hasContainerEvidence: false, hasKeychainIdentity: true, hasClassicalIdentity: false,
        hasClassicalMove: false),
      .reinstallRecovery)
    XCTAssertEqual(
      StartupPolicy.installationState(
        hasContainerEvidence: false, hasKeychainIdentity: false, hasClassicalIdentity: false,
        hasClassicalMove: false),
      .freshInstall)
    XCTAssertEqual(
      StartupPolicy.installationState(
        hasContainerEvidence: true, hasKeychainIdentity: true, hasClassicalIdentity: false,
        hasClassicalMove: false),
      .existingInstall)
    XCTAssertEqual(
      StartupPolicy.installationState(
        hasContainerEvidence: true, hasKeychainIdentity: false, hasClassicalIdentity: false,
        hasClassicalMove: false),
      .missingIdentity)
  }

  func testAnInstallWithAClassicalRootStopsForTheUpgradeWhateverElseItHas() {
    for hasPostQuantumRoot in [false, true] {
      XCTAssertEqual(
        StartupPolicy.installationState(
          hasContainerEvidence: true, hasKeychainIdentity: hasPostQuantumRoot,
          hasClassicalIdentity: true, hasClassicalMove: false),
        .classicalIdentity(cancelledMove: false))
      XCTAssertEqual(
        StartupPolicy.installationState(
          hasContainerEvidence: false, hasKeychainIdentity: hasPostQuantumRoot,
          hasClassicalIdentity: true, hasClassicalMove: false),
        .reinstallRecovery)
    }
  }

  func testAClassicalMoveLeadsToTheUpgradeAndSaysItIsCancelled() {
    for (evidence, postQuantum, classical) in [
      (false, false, false), (true, false, true), (true, true, false), (false, false, true),
    ] {
      XCTAssertEqual(
        StartupPolicy.installationState(
          hasContainerEvidence: evidence, hasKeychainIdentity: postQuantum,
          hasClassicalIdentity: classical, hasClassicalMove: true),
        .classicalIdentity(cancelledMove: true))
    }
  }

  func testAMarkerWithoutAVersionIsAClassicalStagedMove() throws {
    var fields: [String: Any] = [
      "transferID": UUID().uuidString, "archiveDigest": Data(repeating: 1, count: 32),
      "scopedAccounts": ["identity.mls.ed25519.private"], "activated": false,
    ]
    let classicalMarker = try PropertyListSerialization.data(
      fromPropertyList: fields, format: .binary, options: 0)
    XCTAssertTrue(try IdentityMoveStage.isClassicalMarker(classicalMarker))

    fields["formatVersion"] = 2
    let postQuantum = try PropertyListSerialization.data(
      fromPropertyList: fields, format: .binary, options: 0)
    XCTAssertFalse(try IdentityMoveStage.isClassicalMarker(postQuantum))

    for (marker, classical) in [(classicalMarker, true), (postQuantum, false)] {
      let directory = FileManager.default.temporaryDirectory
        .appendingPathComponent("pigeon-stage-\(UUID().uuidString)", isDirectory: true)
      try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
      defer { try? FileManager.default.removeItem(at: directory) }
      let markerURL = directory.appendingPathComponent("pigeon.identity-move.marker")
      try marker.write(to: markerURL)
      let root = InMemoryKeyStore(seed: randomSeed())
      let vault = InMemoryKeyStore(seed: randomSeed())
      let stage = IdentityMoveStage(markerURL: markerURL, rootStore: root, vaultStore: vault)

      try stage.discardIfClassical()

      XCTAssertEqual(stage.isPending, !classical)
      XCTAssertEqual(try root.get() == nil, classical)
      XCTAssertEqual(try vault.get() == nil, classical)
    }
  }

  func testUnlockedStartupLoadsFullServices() {
    XCTAssertEqual(
      StartupPolicy.identityCreationPolicy(protectedDataAvailable: true),
      .allowCreation)
    XCTAssertTrue(
      StartupPolicy.shouldAttemptIdentityLoad(
        protectedDataAvailable: true, backgroundDeliveryEnabled: false))
    XCTAssertEqual(
      StartupPolicy.mode(
        protectedDataAvailable: true, backgroundDeliveryEnabled: false,
        identityReadable: true),
      .unlocked)
  }

  func testLockedAfterFirstUnlockStartsTransportOnlyWhenOptedIn() {
    XCTAssertTrue(
      StartupPolicy.shouldAttemptIdentityLoad(
        protectedDataAvailable: false, backgroundDeliveryEnabled: true))
    XCTAssertEqual(
      StartupPolicy.mode(
        protectedDataAvailable: false, backgroundDeliveryEnabled: true,
        identityReadable: true),
      .lockedTransportOnly)
  }

  func testLockedBeforeFirstUnlockWaitsWhenIdentityIsUnreadable() {
    XCTAssertEqual(
      StartupPolicy.identityCreationPolicy(protectedDataAvailable: false),
      .existingOnly)
    XCTAssertEqual(
      StartupPolicy.mode(
        protectedDataAvailable: false, backgroundDeliveryEnabled: true,
        identityReadable: false),
      .waitForUnlock)
  }

  func testLockedOptOutDoesNotAttemptIdentityLoad() {
    XCTAssertFalse(
      StartupPolicy.shouldAttemptIdentityLoad(
        protectedDataAvailable: false, backgroundDeliveryEnabled: false))
    XCTAssertEqual(
      StartupPolicy.mode(
        protectedDataAvailable: false, backgroundDeliveryEnabled: false,
        identityReadable: true),
      .waitForUnlock)
  }

  func testLockedEnvelopeIsUnacknowledgedAndDrainedAfterVaultUnlock() throws {
    let identity = try IdentityManager(
      store: InMemoryKeyStore(seed: randomSeed()))
    let manager = SessionManager(identity: identity, mesh: MeshService(transport: NoopTransport()))
    var notificationCount = 0
    manager.onIncomingNotification = { notificationCount += 1 }
    let envelope = SessionEnvelope(
      type: .pairwise, sender: Data(repeating: 7, count: 32),
      recipient: try XCTUnwrap(manager.myMailboxAddress), payload: Data([1, 2, 3]))

    XCTAssertEqual(
      manager.handleInbound(envelope.encoded(), channel: .relay(host: "relay.example")),
      .retryAfterRestart)
    XCTAssertFalse(manager.lockedInbox.isEmpty)
    XCTAssertEqual(notificationCount, 1)

    let key = SymmetricKey(size: .bits256)
    let store = EncryptedStore(key: key, fileName: "startup-locked-inbox.store")
    wipeStoreFamily(store)
    defer { wipeStoreFamily(store) }
    try manager.attachStore(store)

    XCTAssertTrue(manager.lockedInbox.isEmpty)
  }
}
