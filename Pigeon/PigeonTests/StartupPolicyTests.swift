import CryptoKit
import PigeonFFI
import XCTest

@testable import Pigeon

@MainActor
final class StartupPolicyTests: XCTestCase {

  func testSurvivingIdentityWithoutContainerEvidenceRequiresExplicitRecovery() {
    XCTAssertEqual(
      StartupPolicy.installationState(
        hasContainerEvidence: false, hasKeychainIdentity: true),
      .reinstallRecovery)
    XCTAssertEqual(
      StartupPolicy.installationState(
        hasContainerEvidence: false, hasKeychainIdentity: false),
      .freshInstall)
    XCTAssertEqual(
      StartupPolicy.installationState(
        hasContainerEvidence: true, hasKeychainIdentity: true),
      .existingInstall)
    XCTAssertEqual(
      StartupPolicy.installationState(
        hasContainerEvidence: true, hasKeychainIdentity: false),
      .missingIdentity)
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
      store: InMemoryKeyStore(seed: randomSeed()),
      postQuantumStore: InMemoryKeyStore(seed: randomSeed()))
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
