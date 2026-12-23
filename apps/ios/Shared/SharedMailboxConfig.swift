/// Names that the app and its notification extension share.
nonisolated enum SharedMailboxConfig {
  static let appGroup = "group.com.isaiah-harville.Pigeon"

  static let keychainService = "com.isaiah-harville.Pigeon.keys"
  /// The 32-byte ML-DSA-65 root seed. The app writes it; the extension reads it
  /// to sign the relay challenge.
  static let rootSeedAccount = "identity.root.mldsa65.seed"
  /// Info.plist key carrying `$(AppIdentifierPrefix)com.isaiah-harville.Pigeon`,
  /// the app's default Keychain access group, which both targets share.
  static let keychainAccessGroupInfoKey = "PigeonKeychainAccessGroup"
}
