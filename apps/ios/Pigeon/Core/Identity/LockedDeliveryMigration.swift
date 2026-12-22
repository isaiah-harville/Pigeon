import Foundation

/// Builds before 2.0.1 let the user turn off receiving while locked, which
/// stored the root seed `whenUnlocked` and recorded the choice in these two
/// defaults. Either key still present means the rewrite has not landed yet.
enum LockedDeliveryMigration {
  static let legacyKey = "pigeon.background.delivery"
  static let legacySharedKey = "pigeon.spool.enabled"

  /// Runs only while protected data is available, since the Keychain item must
  /// be readable to rewrite it. A failed rewrite keeps both keys, so the next
  /// unlocked launch tries again.
  static func run(identity: IdentityManager) throws {
    try run(
      identity: identity, defaults: .standard,
      sharedDefaults: UserDefaults(suiteName: SharedMailboxConfig.appGroup))
  }

  static func run(
    identity: IdentityManager, defaults: UserDefaults, sharedDefaults: UserDefaults?
  ) throws {
    guard
      defaults.object(forKey: legacyKey) != nil
        || sharedDefaults?.object(forKey: legacySharedKey) != nil
    else { return }
    try identity.applyKeychainAccessibility()
    defaults.removeObject(forKey: legacyKey)
    sharedDefaults?.removeObject(forKey: legacySharedKey)
  }
}
