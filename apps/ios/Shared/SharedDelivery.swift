import Foundation
import PigeonClientSDK

/// The mailbox drain that the app and its notification extension share.
nonisolated enum SharedDelivery {
  /// Nil when the app group is unavailable, as in an unsigned build.
  static var standard: BackgroundDelivery? {
    guard
      let container = FileManager.default.containerURL(
        forSecurityApplicationGroupIdentifier: SharedMailboxConfig.appGroup)
    else { return nil }
    return BackgroundDelivery(
      directory: container.appendingPathComponent("Wake", isDirectory: true),
      identity: KeychainIdentity.Location(
        service: SharedMailboxConfig.keychainService, rootAccessGroup: accessGroup))
  }

  private static var accessGroup: String? {
    let value =
      Bundle.main.object(forInfoDictionaryKey: SharedMailboxConfig.keychainAccessGroupInfoKey)
      as? String
    guard let value, !value.isEmpty, !value.hasPrefix("$(") else { return nil }
    return value
  }
}
