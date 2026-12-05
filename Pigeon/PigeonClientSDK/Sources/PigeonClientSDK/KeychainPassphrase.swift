// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import Security

/// A random vault passphrase kept in the Keychain, for hosts whose users do
/// not type one. The item stays on this device, never syncs or migrates to
/// a backup, and is readable after the first unlock since boot, so the
/// client can open its vault and keep receiving while the screen is locked.
public enum KeychainPassphrase {
  public struct Failure: Error, CustomStringConvertible {
    public let status: OSStatus
    public var description: String {
      let reason = SecCopyErrorMessageString(status, nil) as String? ?? "unknown error"
      return "the Keychain refused the Pigeon vault passphrase (OSStatus \(status): \(reason))"
    }
  }

  /// The passphrase stored under `service` and `account`, made from 32
  /// random bytes the first time.
  public static func loadOrCreate(service: String, account: String) throws -> String {
    if let existing = try load(service: service, account: account) {
      return existing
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
