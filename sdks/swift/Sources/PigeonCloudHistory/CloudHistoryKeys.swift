// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import PigeonClientSDK
import Security

/// The user's history keys in iCloud Keychain, which is end-to-end encrypted
/// between their devices. **These are the only keys of the SDK that sync.** For
/// a user with a recovery key, they include what a device needs to back up
/// under it, and never the recovery key itself.
/// With iCloud Keychain off, they stay on this device, and other devices get
/// new messages only.
public final class CloudHistoryKeys: HistoryKeyStore {
  private let service: String
  private let accessGroup: String?
  private let keychain: any KeychainAccess

  /// Pass the same `account` as to `CloudHistoryStore`. Devices share keys
  /// only within one access group, which is the app's own by default.
  public convenience init(account: String, accessGroup: String? = nil) {
    self.init(account: account, accessGroup: accessGroup, keychain: SystemKeychain())
  }

  init(account: String, accessGroup: String?, keychain: any KeychainAccess) {
    self.service = "app.pigeonwire.history-key.\(HistoryScope.tag(of: account))"
    self.accessGroup = accessGroup
    self.keychain = keychain
  }

  private var query: [String: Any] {
    var query: [String: Any] = [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: service,
      kSecAttrSynchronizable as String: true,
      kSecUseDataProtectionKeychain as String: true,
    ]
    if let accessGroup { query[kSecAttrAccessGroup as String] = accessGroup }
    return query
  }

  /// The Keychain gives passwords back one at a time only, so this lists the
  /// accounts first. A key that another device removes in between is skipped.
  public func allKeys() throws -> [Data] {
    let list: [String: Any] = [
      kSecReturnAttributes as String: true,
      kSecMatchLimit as String: kSecMatchLimitAll,
    ]
    let (status, found) = keychain.copy(query.merging(list) { $1 })
    if status == errSecItemNotFound { return [] }
    try check(status)
    let accounts = (found as? [[String: Any]] ?? [])
      .compactMap { $0[kSecAttrAccount as String] as? String }
    return try accounts.compactMap(key)
  }

  private func key(_ account: String) throws -> Data? {
    let one: [String: Any] = [
      kSecAttrAccount as String: account,
      kSecReturnData as String: true,
      kSecMatchLimit as String: kSecMatchLimitOne,
    ]
    let (status, found) = keychain.copy(query.merging(one) { $1 })
    if status == errSecItemNotFound { return nil }
    try check(status)
    return found as? Data
  }

  public func addKey(id: Data, key: Data) throws {
    let item: [String: Any] = [
      kSecAttrAccount as String: id.hex,
      kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlocked,
      kSecValueData as String: key,
    ]
    let status = keychain.add(query.merging(item) { $1 })
    if status != errSecDuplicateItem { try check(status) }
  }

  public func removeKey(id: Data) throws {
    let status = keychain.delete(query.merging([kSecAttrAccount as String: id.hex]) { $1 })
    if status != errSecItemNotFound { try check(status) }
  }

  private func check(_ status: OSStatus) throws {
    switch status {
    case errSecSuccess: return
    case errSecInteractionNotAllowed: throw HistoryStoreError.KeysUnavailable
    default:
      throw HistoryStoreError.Unavailable(message: KeychainKeyError(status).description)
    }
  }
}
