// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import LocalAuthentication
import Security

/// The 32-byte key that seals a vault, readable only while the device is
/// unlocked and only after Face ID, Touch ID, or the passcode. It never
/// syncs and never leaves the device. A device without a passcode has no
/// owner to ask for, so there alone the key is kept without that question,
/// and the first `load` after a passcode is set moves it behind the question.
///
/// Read it once to open the client, which keeps it in memory. While the phone
/// is locked `load` throws `.locked`: call `BackgroundDelivery.drain` instead
/// of opening the client.
public struct KeychainVaultKey: Sendable {
  private let service: String
  private let account: String
  private let keychain: any KeychainAccess
  private let hasPasscode: @Sendable () -> Bool

  public init(service: String, account: String) {
    self.init(service: service, account: account, keychain: SystemKeychain()) {
      LAContext().canEvaluatePolicy(.deviceOwnerAuthentication, error: nil)
    }
  }

  init(
    service: String, account: String, keychain: any KeychainAccess,
    hasPasscode: @escaping @Sendable () -> Bool
  ) {
    self.service = service
    self.account = account
    self.keychain = keychain
    self.hasPasscode = hasPasscode
  }

  private var item: KeychainItem {
    KeychainItem(service: service, account: account, keychain: keychain)
  }

  /// A second copy, there only while the key moves behind the question.
  private var moving: KeychainItem {
    KeychainItem(service: service, account: account + ".gated", keychain: keychain)
  }

  /// Makes and stores a key. Throws `.alreadyExists` rather than replace one:
  /// without its key a vault never opens again. If the device has a passcode
  /// and the Keychain refuses to ask for it, this throws and stores nothing.
  public func create() throws(KeychainKeyError) -> Data {
    guard !isStored(moving) else { throw .alreadyExists }
    let key = try random32Bytes()
    try item.add(key, protection: hasPasscode() ? Self.ownerPresent() : Self.whileUnlocked)
    return key
  }

  /// The key, after asking for the owner with `reason`. It blocks while the
  /// system asks, so call it off the main actor. `.missing` beside an existing
  /// vault means that vault can never be opened again; never answer it by
  /// making a new key without telling the user.
  public func load(reason: String) throws(KeychainKeyError) -> Data {
    let asking = LAContext()
    asking.localizedReason = reason
    let owner = [kSecUseAuthenticationContext as String: asking]
    if let unguarded = try? item.read(with: quietly) {
      return hasPasscode() ? try guarded(unguarded, owner) : unguarded
    }
    do throws(KeychainKeyError) {
      let key = try item.read(with: owner)
      try? moving.delete()
      return key
    } catch .missing {
      let key = try moving.read(with: owner)
      settle(key, owner)
      return key
    }
  }

  /// Deletes the key. The vault it sealed can no longer be opened.
  public func delete() throws(KeychainKeyError) {
    try item.delete()
    try moving.delete()
  }

  /// Moves the key behind the owner's presence. One readable copy exists at
  /// every step, so a crash or a refused write never loses it. If the Keychain
  /// will not store the guarded copy, the key stays as it was and the next
  /// `load` tries again.
  private func guarded(_ key: Data, _ owner: [String: Any]) throws(KeychainKeyError) -> Data {
    try? moving.delete()
    do throws(KeychainKeyError) {
      try moving.add(key, protection: Self.ownerPresent())
      guard try moving.read(with: owner) == key else { throw .missing }
      try item.delete()
    } catch {
      try? moving.delete()
      if error == .ownerRefused { throw error }
      return key
    }
    settle(key, owner)
    return key
  }

  /// Puts the key under its own name and drops the moving copy, or leaves the
  /// moving copy for the next `load`.
  private func settle(_ key: Data, _ owner: [String: Any]) {
    guard let protection = try? Self.ownerPresent(),
      (try? item.add(key, protection: protection)) != nil
    else { return }
    if (try? item.read(with: owner)) == key {
      try? moving.delete()
    } else {
      try? item.delete()
    }
  }

  private func isStored(_ item: KeychainItem) -> Bool {
    do throws(KeychainKeyError) {
      _ = try item.read(with: quietly)
      return true
    } catch {
      return error != .missing
    }
  }

  /// Fails instead of asking for the owner, so a guarded key is unreadable.
  private var quietly: [String: Any] {
    let context = LAContext()
    context.interactionNotAllowed = true
    return [kSecUseAuthenticationContext as String: context]
  }

  private static var whileUnlocked: [String: Any] {
    [kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly]
  }

  private static func ownerPresent() throws(KeychainKeyError) -> [String: Any] {
    guard
      let access = SecAccessControlCreateWithFlags(
        nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly, .userPresence, nil)
    else { throw .failed(errSecParam) }
    return [kSecAttrAccessControl as String: access]
  }
}
