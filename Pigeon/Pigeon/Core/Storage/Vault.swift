import CryptoKit
import Foundation
import LocalAuthentication
import Security

enum VaultError: Error {
  case accessControlFailed
  case keychainFailed(OSStatus)
  case authenticationFailed
  case missingStoredKey
}

@MainActor
@Observable
final class Vault {

  nonisolated private static let service = "com.isaiah-harville.Pigeon.vault"
  nonisolated private static let account = "vault.dek"
  nonisolated private static let initializedKey = "pigeon.vault.initialized"

  private(set) var isUnlocked = false
  private(set) var key: SymmetricKey?

  func unlock() async throws {
    try await unlock(reason: "Unlock your Pigeon messages")
  }

  func unlock(reason: String) async throws {
    if isUnlocked { return }
    let keyData = try await Self.loadOrCreateKey(reason: reason)
    self.key = SymmetricKey(data: keyData)
    self.isUnlocked = true
  }

  /// Destructive actions must never reuse launch-time auth. A device with no
  /// passcode has no owner authentication to ask for and stores the DEK
  /// ungated, so there the caller's own confirmation is the consent.
  func authorizeDestructiveAction(reason: String) async throws {
    let context = LAContext()
    context.localizedReason = reason
    var unavailable: NSError?
    guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &unavailable) else {
      if unavailable?.code == LAError.passcodeNotSet.rawValue { return }
      throw VaultError.authenticationFailed
    }
    do {
      guard
        try await context.evaluatePolicy(
          .deviceOwnerAuthentication, localizedReason: reason)
      else { throw VaultError.authenticationFailed }
    } catch {
      throw VaultError.authenticationFailed
    }
  }

  /// Updating the active Keychain item preserves its access control atomically.
  func replaceKeyAfterCleanSlate(with keyData: Data) throws {
    try Self.promoteCleanSlateKey(keyData)
    key = SymmetricKey(data: keyData)
    isUnlocked = true
  }

  nonisolated static func replaceStoredKeyAfterCleanSlate(with keyData: Data) throws {
    try promoteCleanSlateKey(keyData)
  }

  // Keychain work runs off the main actor because reading a presence-gated
  // item blocks while the system auth UI is shown.
  nonisolated private static func loadOrCreateKey(reason: String) async throws -> Data {
    try await withCheckedThrowingContinuation { continuation in
      DispatchQueue.global(qos: .userInitiated).async {
        do {
          continuation.resume(returning: try loadOrCreateKeySync(reason: reason))
        } catch {
          continuation.resume(throwing: error)
        }
      }
    }
  }

  nonisolated private static func loadOrCreateKeySync(reason: String) throws -> Data {
    let context = LAContext()
    context.localizedReason = reason

    let readQuery: [String: Any] = [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: service,
      kSecAttrAccount as String: account,
      kSecReturnData as String: true,
      kSecMatchLimit as String: kSecMatchLimitOne,
      kSecUseAuthenticationContext as String: context,
    ]
    var result: CFTypeRef?
    let status = SecItemCopyMatching(readQuery as CFDictionary, &result)
    switch status {
    case errSecSuccess:
      guard let data = result as? Data else { throw VaultError.keychainFailed(status) }
      UserDefaults.standard.set(true, forKey: initializedKey)
      return data
    case errSecItemNotFound:
      // A lost DEK must never silently start a fresh encrypted history under
      // the existing identity and trust root.
      try checkNewKeyCreationAllowed(
        wasInitialized: UserDefaults.standard.bool(forKey: initializedKey))
      let data = try createKey()
      UserDefaults.standard.set(true, forKey: initializedKey)
      return data
    case errSecUserCanceled, errSecAuthFailed:
      throw VaultError.authenticationFailed
    default:
      throw VaultError.keychainFailed(status)
    }
  }

  nonisolated static func checkNewKeyCreationAllowed(wasInitialized: Bool) throws {
    if wasInitialized { throw VaultError.missingStoredKey }
  }

  nonisolated private static func createKey() throws -> Data {
    let keyData = SymmetricKey(size: .bits256).withUnsafeBytes { Data($0) }

    // Only a device with no biometrics *and* no passcode may store the DEK
    // ungated (e.g. a dev Mac) — otherwise the app couldn't run at all there.
    // Everywhere else the presence gate is mandatory: a failure to apply it is
    // surfaced, never silently downgraded to an item any process running as this
    // app could read whenever the device is unlocked.
    return try store(keyData, presenceGated: canGateOnPresence)
  }

  nonisolated private static func promoteCleanSlateKey(_ keyData: Data) throws {
    guard keyData.count == 32 else { throw VaultError.authenticationFailed }
    let query: [String: Any] = [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: service,
      kSecAttrAccount as String: account,
    ]
    let status = SecItemUpdate(
      query as CFDictionary,
      [kSecValueData as String: keyData] as CFDictionary)
    if status == errSecItemNotFound {
      _ = try store(keyData, presenceGated: canGateOnPresence)
    } else if status != errSecSuccess {
      throw VaultError.keychainFailed(status)
    }
    let stored = try loadOrCreateKeySync(reason: "Finish erasing Pigeon data")
    guard stored == keyData else { throw VaultError.authenticationFailed }
    UserDefaults.standard.set(true, forKey: initializedKey)
  }

  nonisolated private static var canGateOnPresence: Bool {
    LAContext().canEvaluatePolicy(.deviceOwnerAuthentication, error: nil)
  }

  nonisolated private static func store(_ keyData: Data, presenceGated: Bool) throws -> Data {
    var query: [String: Any] = [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: service,
      kSecAttrAccount as String: account,
      kSecValueData as String: keyData,
    ]
    if presenceGated {
      guard
        let access = SecAccessControlCreateWithFlags(
          nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly, .userPresence, nil)
      else { throw VaultError.accessControlFailed }
      query[kSecAttrAccessControl as String] = access
    } else {
      query[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
    }
    let status = SecItemAdd(query as CFDictionary, nil)
    guard status == errSecSuccess else { throw VaultError.keychainFailed(status) }
    return keyData
  }
}
