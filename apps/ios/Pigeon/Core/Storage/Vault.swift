import CryptoKit
import Foundation
import LocalAuthentication

nonisolated enum VaultError: Error {
  case accessControlFailed
  case keychainFailed(OSStatus)
  case authenticationFailed
  case missingStoredKey
}

@MainActor
@Observable
final class Vault {

  nonisolated private static let initializedKey = "pigeon.vault.initialized"

  private(set) var isUnlocked = false
  private(set) var key: SymmetricKey?
  /// Face ID or the passcode prompt is up, which makes the scene inactive.
  private(set) var isAuthenticating = false

  func unlock() async throws {
    try await unlock(reason: "Unlock your Pigeon messages")
  }

  func unlock(reason: String) async throws {
    if isUnlocked { return }
    isAuthenticating = true
    defer { isAuthenticating = false }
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
    isAuthenticating = true
    defer { isAuthenticating = false }
    do {
      guard
        try await context.evaluatePolicy(
          .deviceOwnerAuthentication, localizedReason: reason)
      else { throw VaultError.authenticationFailed }
    } catch {
      throw VaultError.authenticationFailed
    }
  }

  func replaceKeyAfterCleanSlate(with keyData: Data) throws {
    try Self.replaceStoredKeyAfterCleanSlate(with: keyData)
    key = SymmetricKey(data: keyData)
    isUnlocked = true
  }

  nonisolated static func replaceStoredKeyAfterCleanSlate(with keyData: Data) throws {
    try VaultKeychain.device.replace(with: keyData, reason: "Finish erasing Pigeon data")
    UserDefaults.standard.set(true, forKey: initializedKey)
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
    let keychain = VaultKeychain.device
    let data: Data
    if let stored = try keychain.load(reason: reason) {
      data = stored
    } else {
      // A lost DEK must never silently start a fresh encrypted history under
      // the existing identity and trust root.
      try checkNewKeyCreationAllowed(
        wasInitialized: UserDefaults.standard.bool(forKey: initializedKey))
      data = try keychain.create()
    }
    UserDefaults.standard.set(true, forKey: initializedKey)
    return data
  }

  nonisolated static func checkNewKeyCreationAllowed(wasInitialized: Bool) throws {
    if wasInitialized { throw VaultError.missingStoredKey }
  }
}
