// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import Security

/// A random vault passphrase kept in the Keychain, for hosts whose users do
/// not type one. On iOS the item stays on this device, never syncs or
/// migrates to another one through a backup, and is readable after the first
/// unlock since boot, so the client can open its vault and keep receiving
/// while the screen is locked. On macOS the item is in the user's login
/// keychain, which does not apply those rules: it never syncs through iCloud,
/// but it is backed up and migrated with the user's account.
public enum KeychainPassphrase {
  public struct Failure: Error, CustomStringConvertible {
    public let status: OSStatus
    public var description: String {
      let reason = SecCopyErrorMessageString(status, nil) as String? ?? "unknown error"
      return "the Keychain refused the Pigeon vault passphrase (OSStatus \(status): \(reason))"
    }
  }

  /// The vault in `storage` exists, but the Keychain has no passphrase for
  /// it: the vault was restored or copied from another device, or the item
  /// was deleted. The vault can never be opened again. Tell the user, then
  /// delete `storage` and create a new identity. Contacts see it as a new
  /// person, so they add it again and compare safety numbers.
  public struct MissingForVault: Error, CustomStringConvertible {
    public let storage: URL
    public var description: String {
      "the Keychain has no passphrase for the Pigeon vault in \(storage.path), so it cannot be "
        + "opened; delete it and create a new identity"
    }
  }

  /// The passphrase stored under `service` and `account` for the vault in
  /// `storage`, made from 32 random bytes the first time. Throws
  /// `MissingForVault` instead of making one beside a vault it cannot open.
  public static func loadOrCreate(service: String, account: String, storage: URL) throws -> String {
    if let existing = try load(service: service, account: account) {
      return existing
    }
    guard !messagingIdentityExists(storageDir: storage.path) else {
      throw MissingForVault(storage: storage)
    }
    var bytes = [UInt8](repeating: 0, count: 32)
    let generated = SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes)
    guard generated == errSecSuccess else { throw Failure(status: generated) }
    let passphrase = Data(bytes).base64EncodedString()
    var item = query(service: service, account: account)
    item[kSecValueData as String] = Data(passphrase.utf8)
    item[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
    let added = SecItemAdd(item as CFDictionary, nil)
    if added == errSecDuplicateItem, let raced = try load(service: service, account: account) {
      return raced
    }
    guard added == errSecSuccess else { throw Failure(status: added) }
    return passphrase
  }

  /// Deletes the stored passphrase. The vault it sealed can no longer be
  /// opened, so a host does this only when it deletes the vault too.
  public static func delete(service: String, account: String) throws {
    let status = SecItemDelete(query(service: service, account: account) as CFDictionary)
    guard status == errSecSuccess || status == errSecItemNotFound else {
      throw Failure(status: status)
    }
  }

  private static func load(service: String, account: String) throws -> String? {
    var request = query(service: service, account: account)
    request[kSecReturnData as String] = true
    request[kSecMatchLimit as String] = kSecMatchLimitOne
    var result: CFTypeRef?
    let status = SecItemCopyMatching(request as CFDictionary, &result)
    if status == errSecItemNotFound { return nil }
    guard status == errSecSuccess else { throw Failure(status: status) }
    guard let data = result as? Data, let passphrase = String(bytes: data, encoding: .utf8) else {
      throw Failure(status: errSecDecode)
    }
    return passphrase
  }

  private static func query(service: String, account: String) -> [String: Any] {
    [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: service,
      kSecAttrAccount as String: account,
      kSecAttrSynchronizable as String: false,
    ]
  }
}
