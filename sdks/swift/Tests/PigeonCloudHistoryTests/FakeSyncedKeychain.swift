// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import Security

@testable import PigeonClientSDK

/// The iCloud Keychain of one person. Each device has its own copy, which gets
/// what the others changed when `arrive` is called on it.
final class FakeICloudKeychain: @unchecked Sendable {
  fileprivate let lock = NSLock()
  fileprivate var items: [String: [String: Any]] = [:]
}

final class FakeSyncedKeychain: KeychainAccess, @unchecked Sendable {
  private let cloud: FakeICloudKeychain
  private var items: [String: [String: Any]] = [:]
  private var locked = false
  private var synced = true

  init(_ cloud: FakeICloudKeychain) { self.cloud = cloud }

  var isLocked: Bool {
    get { cloud.lock.withLock { locked } }
    set { cloud.lock.withLock { locked = newValue } }
  }

  /// Whether iCloud Keychain is on for this device.
  var isSynced: Bool {
    get { cloud.lock.withLock { synced } }
    set { cloud.lock.withLock { synced = newValue } }
  }

  var held: [[String: Any]] { cloud.lock.withLock { Array(items.values) } }

  func arrive() { cloud.lock.withLock { if synced { items = cloud.items } } }

  /// What a reset of iCloud Keychain leaves.
  func lose() {
    cloud.lock.withLock {
      items = [:]
      cloud.items = [:]
    }
  }

  func copy(_ query: [String: Any]) -> (OSStatus, CFTypeRef?) {
    cloud.lock.withLock {
      let found = matches(query)
      if found.isEmpty { return (errSecItemNotFound, nil) }
      if query[kSecReturnAttributes as String] != nil {
        let listed = found.map { [kSecAttrAccount as String: $0[kSecAttrAccount as String] ?? ""] }
        return (errSecSuccess, listed as CFArray)
      }
      if locked { return (errSecInteractionNotAllowed, nil) }
      return (errSecSuccess, found[0][kSecValueData as String] as? NSData)
    }
  }

  func add(_ item: [String: Any]) -> OSStatus {
    cloud.lock.withLock {
      if locked { return errSecInteractionNotAllowed }
      let name = Self.name(item)
      if items[name] != nil { return errSecDuplicateItem }
      items[name] = item
      if synced { cloud.items[name] = item }
      return errSecSuccess
    }
  }

  func delete(_ query: [String: Any]) -> OSStatus {
    cloud.lock.withLock {
      let found = matches(query).map(Self.name)
      for name in found {
        items[name] = nil
        if synced { cloud.items[name] = nil }
      }
      return found.isEmpty ? errSecItemNotFound : errSecSuccess
    }
  }

  /// Only a query that asks for synced items finds them.
  private func matches(_ query: [String: Any]) -> [[String: Any]] {
    guard query[kSecAttrSynchronizable as String] as? Bool == true else { return [] }
    return items.values.filter { item in
      [kSecAttrService, kSecAttrAccount].allSatisfy { key in
        guard let wanted = query[key as String] as? String else { return true }
        return item[key as String] as? String == wanted
      }
    }
  }

  private static func name(_ item: [String: Any]) -> String {
    [kSecAttrService, kSecAttrAccount].map { item[$0 as String] as? String ?? "" }
      .joined(separator: "/")
  }
}
