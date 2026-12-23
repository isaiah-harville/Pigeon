// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import Security

/// Why a key in the Keychain could not be used.
public enum KeychainKeyError: Error, Equatable, CustomStringConvertible {
  /// The phone is locked and the key is readable only while it is unlocked.
  /// Try again after the unlock.
  case locked
  /// The person cancelled or failed Face ID, Touch ID, or the passcode.
  case ownerRefused
  /// No key is stored.
  case missing
  /// `create` found a key already stored.
  case alreadyExists
  case failed(OSStatus)

  package init(_ status: OSStatus) {
    self =
      switch status {
      case errSecInteractionNotAllowed: .locked
      case errSecUserCanceled, errSecAuthFailed: .ownerRefused
      case errSecItemNotFound: .missing
      case errSecDuplicateItem: .alreadyExists
      default: .failed(status)
      }
  }

  public var description: String {
    switch self {
    case .locked: "the key is unreadable while the device is locked"
    case .ownerRefused: "the device owner did not confirm"
    case .missing: "the Keychain holds no such key"
    case .alreadyExists: "the Keychain already holds this key"
    case .failed(let status):
      "the Keychain failed (OSStatus \(status): "
        + "\(SecCopyErrorMessageString(status, nil) as String? ?? "unknown error"))"
    }
  }
}

/// The Keychain calls the key stores make, so tests can stand in for a device
/// that locks or gets a passcode.
package protocol KeychainAccess: Sendable {
  func copy(_ query: [String: Any]) -> (OSStatus, CFTypeRef?)
  func add(_ item: [String: Any]) -> OSStatus
  func delete(_ query: [String: Any]) -> OSStatus
}

package struct SystemKeychain: KeychainAccess {
  package init() {}

  package func copy(_ query: [String: Any]) -> (OSStatus, CFTypeRef?) {
    var result: CFTypeRef?
    let status = SecItemCopyMatching(query as CFDictionary, &result)
    return (status, result)
  }

  package func add(_ item: [String: Any]) -> OSStatus { SecItemAdd(item as CFDictionary, nil) }
  package func delete(_ query: [String: Any]) -> OSStatus {
    SecItemDelete(query as CFDictionary)
  }
}

/// One generic password that never leaves this device.
struct KeychainItem {
  let service: String
  let account: String
  var accessGroup: String?
  let keychain: any KeychainAccess

  private var query: [String: Any] {
    var query: [String: Any] = [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: service,
      kSecAttrAccount as String: account,
      kSecAttrSynchronizable as String: false,
    ]
    if let accessGroup { query[kSecAttrAccessGroup as String] = accessGroup }
    return query
  }

  func read() throws(KeychainKeyError) -> Data { try read(with: [:]) }

  func read(with options: [String: Any]) throws(KeychainKeyError) -> Data {
    var request = query.merging(options) { $1 }
    request[kSecReturnData as String] = true
    request[kSecMatchLimit as String] = kSecMatchLimitOne
    let (status, result) = keychain.copy(request)
    guard status == errSecSuccess else { throw KeychainKeyError(status) }
    guard let data = result as? Data else { throw .failed(errSecDecode) }
    return data
  }

  /// `protection` says when the item is readable.
  func add(_ data: Data, protection: [String: Any]) throws(KeychainKeyError) {
    var item = query.merging(protection) { $1 }
    item[kSecValueData as String] = data
    let status = keychain.add(item)
    guard status == errSecSuccess else { throw KeychainKeyError(status) }
  }

  func delete() throws(KeychainKeyError) {
    let status = keychain.delete(query)
    guard status == errSecSuccess || status == errSecItemNotFound else {
      throw KeychainKeyError(status)
    }
  }
}

func random32Bytes() throws(KeychainKeyError) -> Data {
  var bytes = [UInt8](repeating: 0, count: 32)
  let status = SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes)
  guard status == errSecSuccess else { throw KeychainKeyError(status) }
  return Data(bytes)
}
