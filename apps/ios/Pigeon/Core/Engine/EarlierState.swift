import Foundation

/// What a version before 2.6 left that nothing reads once the engine has its
/// state. The checkpoint file stays: the import replaced its content with a
/// marker that makes an older app refuse to start over.
enum EarlierState {
  private static let sharedKeys = ["pigeon.spool.mailbox", "pigeon.spool.relays"]

  /// Call only once the engine is open, so its vault holds everything.
  static func delete(beside store: EncryptedStore) throws {
    try store.deleteAbandonedWrites()
    guard store.isDefaultStore else { return }
    RelaySettings.forgetDroppedRelays()
    let shared = UserDefaults(suiteName: SharedMailboxConfig.appGroup)
    for key in sharedKeys { shared?.removeObject(forKey: key) }
  }
}
