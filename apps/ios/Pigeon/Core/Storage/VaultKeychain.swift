import CryptoKit
import Foundation
import LocalAuthentication
import Security

/// Where the vault key is stored. A device with no passcode has no owner
/// presence to ask for, so there alone the key is stored without the gate. The
/// first unlock after a passcode is set stores it again behind the gate.
nonisolated struct VaultKeychain {
  static let service = "com.isaiah-harville.Pigeon.vault"
  static let account = "vault.dek"
  /// Holds a second gated copy only while the key moves behind the gate.
  static let stagedAccount = "vault.dek.gated"

  static var device: VaultKeychain {
    VaultKeychain(client: SystemKeychainClient()) {
      LAContext().canEvaluatePolicy(.deviceOwnerAuthentication, error: nil)
    }
  }

  let client: any KeychainClient
  let canGateOnPresence: () -> Bool

  /// The stored key, or nil when there is none.
  func load(reason: String) throws -> Data? {
    let context = LAContext()
    context.localizedReason = reason
    if let ungated = readWithoutPresence() {
      guard canGateOnPresence() else { return ungated }
      return try gate(ungated, context: context)
    }
    if let gated = try read(Self.account, context: context) {
      delete(Self.stagedAccount)
      return gated
    }
    guard let staged = try read(Self.stagedAccount, context: context) else { return nil }
    promoteStaged(staged, context: context)
    return staged
  }

  /// A failure to apply the gate is surfaced, never downgraded to an item any
  /// process running as this app could read while the device is unlocked.
  func create() throws -> Data {
    let key = SymmetricKey(size: .bits256).withUnsafeBytes { Data($0) }
    try add(key, account: Self.account, presenceGated: canGateOnPresence())
    return key
  }

  /// Updating the item in place keeps its access control.
  func replace(with key: Data, reason: String) throws {
    guard key.count == 32 else { throw VaultError.authenticationFailed }
    let status = client.update(
      Self.query(Self.account), attributes: [kSecValueData as String: key])
    if status == errSecItemNotFound {
      try add(key, account: Self.account, presenceGated: canGateOnPresence())
    } else if status != errSecSuccess {
      throw VaultError.keychainFailed(status)
    }
    delete(Self.stagedAccount)
    guard try load(reason: reason) == key else { throw VaultError.authenticationFailed }
  }

  /// At every step at least one item that reads back as `key` is stored, so a
  /// crash or a refused write can never lose it. A failure other than the
  /// owner refusing leaves the key as it was, for the next unlock to retry.
  private func gate(_ key: Data, context: LAContext) throws -> Data {
    delete(Self.stagedAccount)
    guard (try? add(key, account: Self.stagedAccount, presenceGated: true)) != nil else {
      return key
    }
    let staged: Data?
    do {
      staged = try read(Self.stagedAccount, context: context)
    } catch VaultError.authenticationFailed {
      delete(Self.stagedAccount)
      throw VaultError.authenticationFailed
    } catch {
      staged = nil
    }
    guard staged == key, delete(Self.account) else {
      delete(Self.stagedAccount)
      return key
    }
    promoteStaged(key, context: context)
    return key
  }

  private func promoteStaged(_ key: Data, context: LAContext) {
    guard (try? add(key, account: Self.account, presenceGated: true)) != nil else { return }
    if (try? read(Self.account, context: context)) == key {
      delete(Self.stagedAccount)
    } else {
      delete(Self.account)
    }
  }

  /// The key if it is stored without the presence gate. A gated item refuses a
  /// read that may not ask for the owner.
  private func readWithoutPresence() -> Data? {
    let context = LAContext()
    context.interactionNotAllowed = true
    return try? read(Self.account, context: context)
  }

  private func read(_ account: String, context: LAContext) throws -> Data? {
    var query = Self.query(account)
    query[kSecReturnData as String] = true
    query[kSecMatchLimit as String] = kSecMatchLimitOne
    query[kSecUseAuthenticationContext as String] = context
    let (status, data) = client.copyMatching(query)
    switch status {
    case errSecSuccess:
      guard let data else { throw VaultError.keychainFailed(status) }
      return data
    case errSecItemNotFound:
      return nil
    case errSecUserCanceled, errSecAuthFailed:
      throw VaultError.authenticationFailed
    default:
      throw VaultError.keychainFailed(status)
    }
  }

  private func add(_ key: Data, account: String, presenceGated: Bool) throws {
    var item = Self.query(account)
    item[kSecValueData as String] = key
    if presenceGated {
      guard
        let access = SecAccessControlCreateWithFlags(
          nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly, .userPresence, nil)
      else { throw VaultError.accessControlFailed }
      item[kSecAttrAccessControl as String] = access
    } else {
      item[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
    }
    let status = client.add(item)
    guard status == errSecSuccess else { throw VaultError.keychainFailed(status) }
  }

  @discardableResult
  private func delete(_ account: String) -> Bool {
    let status = client.delete(Self.query(account))
    return status == errSecSuccess || status == errSecItemNotFound
  }

  private static func query(_ account: String) -> [String: Any] {
    [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: service,
      kSecAttrAccount as String: account,
    ]
  }
}
