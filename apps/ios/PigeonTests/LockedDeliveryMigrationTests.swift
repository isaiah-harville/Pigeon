import Foundation
import XCTest

@testable import Pigeon

private final class AccessibilityRecordingKeyStore: KeyStore {
  private enum StoreError: Error {
    case unavailable
  }

  var data: Data?
  var accessibility: KeychainAccessibility
  var rewriteFails = false

  init(seed: Data, accessibility: KeychainAccessibility) {
    self.data = seed
    self.accessibility = accessibility
  }

  func get() throws -> Data? { data }

  func set(_ data: Data, accessibility: KeychainAccessibility) throws {
    self.data = data
    self.accessibility = accessibility
  }

  func setAccessibility(_ accessibility: KeychainAccessibility) throws {
    guard !rewriteFails else { throw StoreError.unavailable }
    self.accessibility = accessibility
  }

  func delete() throws { data = nil }
}

final class LockedDeliveryMigrationTests: XCTestCase {
  private var suites: [String] = []

  override func tearDown() {
    for suite in suites { UserDefaults().removePersistentDomain(forName: suite) }
    super.tearDown()
  }

  private func makeDefaults() throws -> UserDefaults {
    let suite = "LockedDeliveryMigrationTests-\(UUID().uuidString)"
    suites.append(suite)
    return try XCTUnwrap(UserDefaults(suiteName: suite))
  }

  func testAUserWhoTurnedReceivingWhileLockedOffGetsAfterFirstUnlockKeys() throws {
    let store = AccessibilityRecordingKeyStore(seed: randomSeed(), accessibility: .whenUnlocked)
    let identity = try IdentityManager(store: store)
    let defaults = try makeDefaults()
    let shared = try makeDefaults()
    defaults.set(false, forKey: "pigeon.background.delivery")
    shared.set(false, forKey: "pigeon.spool.enabled")

    try LockedDeliveryMigration.run(identity: identity, defaults: defaults, sharedDefaults: shared)

    XCTAssertEqual(store.accessibility, .afterFirstUnlock)
    XCTAssertNil(defaults.object(forKey: "pigeon.background.delivery"))
    XCTAssertNil(shared.object(forKey: "pigeon.spool.enabled"))
  }

  func testAFailedRewriteKeepsTheFlagAndTheNextUnlockedLaunchRetries() throws {
    let store = AccessibilityRecordingKeyStore(seed: randomSeed(), accessibility: .whenUnlocked)
    let identity = try IdentityManager(store: store)
    let defaults = try makeDefaults()
    let shared = try makeDefaults()
    defaults.set(false, forKey: "pigeon.background.delivery")
    shared.set(false, forKey: "pigeon.spool.enabled")
    store.rewriteFails = true

    XCTAssertThrowsError(
      try LockedDeliveryMigration.run(
        identity: identity, defaults: defaults, sharedDefaults: shared))
    XCTAssertEqual(store.accessibility, .whenUnlocked)
    XCTAssertEqual(defaults.object(forKey: "pigeon.background.delivery") as? Bool, false)

    store.rewriteFails = false
    try LockedDeliveryMigration.run(identity: identity, defaults: defaults, sharedDefaults: shared)

    XCTAssertEqual(store.accessibility, .afterFirstUnlock)
    XCTAssertNil(defaults.object(forKey: "pigeon.background.delivery"))
    XCTAssertNil(shared.object(forKey: "pigeon.spool.enabled"))
  }

  func testTheSharedFlagAloneIsRemovedWithTheKeysLeftAfterFirstUnlock() throws {
    let store = AccessibilityRecordingKeyStore(
      seed: randomSeed(), accessibility: .afterFirstUnlock)
    let identity = try IdentityManager(store: store)
    let defaults = try makeDefaults()
    let shared = try makeDefaults()
    shared.set(true, forKey: "pigeon.spool.enabled")

    try LockedDeliveryMigration.run(identity: identity, defaults: defaults, sharedDefaults: shared)

    XCTAssertEqual(store.accessibility, .afterFirstUnlock)
    XCTAssertNil(shared.object(forKey: "pigeon.spool.enabled"))
  }

  func testANewIdentityIsStoredAfterFirstUnlock() throws {
    let store = AccessibilityRecordingKeyStore(seed: Data(), accessibility: .whenUnlocked)
    store.data = nil

    _ = try IdentityManager(store: store)

    XCTAssertEqual(store.accessibility, .afterFirstUnlock)
  }
}
