// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import LocalAuthentication
import Security

@testable import PigeonClientSDK

/// A phone's Keychain: it locks, it gets a passcode, and its owner can say no.
final class FakeKeychain: KeychainAccess, @unchecked Sendable {
  struct Item {
    let data: Data
    /// `nil` for an item behind an access control, which asks for the owner.
    let accessible: String?
    let synchronizable: Bool
    let accessGroup: String?
  }

  private let lock = NSLock()
  private var items: [String: Item] = [:]
  private var state = State()

  struct State {
    var isLocked = false
    var ownerAgrees = true
    var hasPasscode = true
    /// Accounts whose next `add` fails.
    var refusesToAdd: Set<String> = []
    var refusesToDelete: Set<String> = []
  }

  func set<Value>(_ setting: WritableKeyPath<State, Value>, _ value: Value) {
    lock.withLock { state[keyPath: setting] = value }
  }

  var hasPasscode: Bool { lock.withLock { state.hasPasscode } }
  func item(_ account: String) -> Item? { lock.withLock { items[account] } }
  var accounts: Set<String> { lock.withLock { Set(items.keys) } }

  func copy(_ query: [String: Any]) -> (OSStatus, CFTypeRef?) {
    lock.withLock {
      if query[kSecReturnAttributes as String] != nil {
        let found = items.keys.map { [kSecAttrAccount as String: $0] }
        return found.isEmpty ? (errSecItemNotFound, nil) : (errSecSuccess, found as CFArray)
      }
      guard let item = items[account(query)] else { return (errSecItemNotFound, nil) }
      let afterFirstUnlock = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly as String
      if state.isLocked, item.accessible != afterFirstUnlock {
        return (errSecInteractionNotAllowed, nil)
      }
      if item.accessible == nil {
        let context = query[kSecUseAuthenticationContext as String] as? LAContext
        if context?.interactionNotAllowed == true { return (errSecInteractionNotAllowed, nil) }
        if !state.ownerAgrees { return (errSecUserCanceled, nil) }
      }
      return (errSecSuccess, item.data as CFData)
    }
  }

  func add(_ item: [String: Any]) -> OSStatus {
    lock.withLock {
      let account = account(item)
      if items[account] != nil { return errSecDuplicateItem }
      if state.refusesToAdd.remove(account) != nil { return errSecNotAvailable }
      items[account] = Item(
        data: item[kSecValueData as String] as? Data ?? Data(),
        accessible: item[kSecAttrAccessible as String] as? String,
        synchronizable: item[kSecAttrSynchronizable as String] as? Bool ?? false,
        accessGroup: item[kSecAttrAccessGroup as String] as? String)
      return errSecSuccess
    }
  }

  func delete(_ query: [String: Any]) -> OSStatus {
    lock.withLock {
      if state.refusesToDelete.remove(account(query)) != nil { return errSecNotAvailable }
      return items.removeValue(forKey: account(query)) == nil ? errSecItemNotFound : errSecSuccess
    }
  }

  private func account(_ query: [String: Any]) -> String {
    query[kSecAttrAccount as String] as? String ?? ""
  }
}
