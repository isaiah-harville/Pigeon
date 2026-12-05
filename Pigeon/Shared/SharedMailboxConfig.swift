//  The few non-secret facts the notification service extension needs to drain
//  the mailbox while the app is not running: our 32-byte mailbox address (the
//  SHA-256 of the ML-DSA-65 root key) and the relays we receive on. The app
//  mirrors them into the app-group defaults whenever they change. Private keys
//  are never stored here; the extension reads the root seed from the shared
//  Keychain access group, where it is `afterFirstUnlock`.

import Foundation

nonisolated enum SharedMailboxConfig {
  static let appGroup = "group.com.isaiah-harville.Pigeon"

  static let keychainService = "com.isaiah-harville.Pigeon.keys"
  /// The 32-byte ML-DSA-65 root seed. The app writes it; the extension reads it
  /// to sign the relay challenge.
  static let rootSeedAccount = "identity.root.mldsa65.seed"
  /// Info.plist key carrying `$(AppIdentifierPrefix)com.isaiah-harville.Pigeon`,
  /// the app's default Keychain access group, which both targets share.
  static let keychainAccessGroupInfoKey = "PigeonKeychainAccessGroup"

  private static let mailboxKey = "pigeon.spool.mailbox"
  private static let relaysKey = "pigeon.spool.relays"

  struct Snapshot: Equatable, Sendable {
    let mailboxHex: String
    let relayURLs: [URL]
  }

  private static var defaults: UserDefaults? { UserDefaults(suiteName: appGroup) }

  /// Called by the app whenever its receiving relays change. Empty relays mean
  /// "do not drain".
  static func publish(mailboxHex: String, relayURLs: [URL]) {
    guard let defaults else { return }
    defaults.set(mailboxHex, forKey: mailboxKey)
    defaults.set(relayURLs.map(\.absoluteString), forKey: relaysKey)
  }

  static func load() -> Snapshot? {
    guard let defaults,
      let mailboxHex = defaults.string(forKey: mailboxKey),
      mailboxHex.count == 64
    else { return nil }
    let relays = (defaults.stringArray(forKey: relaysKey) ?? []).compactMap(URL.init(string:))
      .filter { ["ws", "wss"].contains($0.scheme?.lowercased() ?? "") }
    return Snapshot(mailboxHex: mailboxHex, relayURLs: relays)
  }
}
