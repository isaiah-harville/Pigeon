// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import CryptoKit
import Foundation
import Security

/// A user's identity keys in the Keychain, for `HostKeyedVault`. Each is an
/// ML-DSA-65 seed that stays on this device and never syncs. The SDK gets
/// signatures, never a key.
///
/// The root key is readable after the first unlock since boot, so a locked
/// phone can still sign in to its mailbox. The MLS key and every group's keys
/// are readable only while the phone is unlocked. Once read they stay in
/// memory, so a client that is running when the screen locks keeps receiving
/// and answering.
public final class KeychainIdentity: PlatformIdentity, @unchecked Sendable {
  /// Where the keys are stored.
  public struct Location: Sendable {
    let service: String
    let rootAccessGroup: String?
    let keychain: any KeychainAccess

    /// `rootAccessGroup` is the Keychain access group the app shares with its
    /// notification service extension only. It applies to the root key; the
    /// others stay in the app's own group.
    public init(service: String, rootAccessGroup: String?) {
      self.init(service: service, rootAccessGroup: rootAccessGroup, keychain: SystemKeychain())
    }

    init(service: String, rootAccessGroup: String?, keychain: any KeychainAccess) {
      self.service = service
      self.rootAccessGroup = rootAccessGroup
      self.keychain = keychain
    }

    var root: KeychainItem {
      KeychainItem(
        service: service, account: "identity.root.mldsa65.seed", accessGroup: rootAccessGroup,
        keychain: keychain)
    }

    func scoped(_ account: String) -> KeychainItem {
      KeychainItem(service: service, account: account, keychain: keychain)
    }

    /// The root seed, for a drain that signs in to the mailbox without the
    /// client.
    func rootSeed() throws(KeychainKeyError) -> Data { try root.read() }
  }

  private static let mlsAccount = "identity.mls.mldsa65.seed"
  private static let groupPrefix = "identity.group."

  private let location: Location
  private let root: MLDSA65.PrivateKey
  private let lock = NSLock()
  private var scoped: [String: MLDSA65.PrivateKey] = [:]

  /// Reads the root key of an existing identity. Throws `.missing` when there
  /// is none, and `.locked` before the first unlock since boot. It never makes
  /// a new identity.
  public init(at location: Location) throws(KeychainKeyError) {
    self.location = location
    self.root = try Self.key(from: location.root.read())
  }

  /// Makes a new identity. Throws `.alreadyExists` when `location` holds one.
  public static func create(at location: Location) throws(KeychainKeyError) -> KeychainIdentity {
    try location.root.add(
      random32Bytes(),
      protection: [
        kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
      ])
    return try KeychainIdentity(at: location)
  }

  /// Deletes every key at `location`, the root key last. After a crash or an
  /// error, call it again.
  public static func erase(at location: Location) throws(KeychainKeyError) {
    let (status, found) = location.keychain.copy([
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: location.service,
      kSecReturnAttributes as String: true,
      kSecMatchLimit as String: kSecMatchLimitAll,
    ])
    guard status == errSecSuccess || status == errSecItemNotFound else {
      throw KeychainKeyError(status)
    }
    let accounts = (found as? [[String: Any]] ?? [])
      .compactMap { $0[kSecAttrAccount as String] as? String }
      .filter { $0 == mlsAccount || $0.hasPrefix(groupPrefix) }
    for account in accounts { try location.scoped(account).delete() }
    try location.root.delete()
  }

  /// Reads the MLS key and these groups' keys into memory, so the client can
  /// sign after the screen locks. It makes no key, and skips one that is
  /// missing or unreadable.
  public func preload(groupIds: [String]) {
    let groups = groupIds.flatMap { id in
      ["capability", "recovery"].map { Self.groupAccount(id, $0) }
    }
    lock.withLock {
      for account in [Self.mlsAccount] + groups { _ = try? storedKey(account) }
    }
  }

  public func ensurePublicKey(purpose: IdentityPurposeRequest) throws -> Data {
    try signer(for: purpose, making: true).publicKey.rawRepresentation
  }

  public func sign(purpose: IdentityPurposeRequest, message: Data) throws -> Data {
    let key = try signer(for: purpose, making: false)
    do {
      return try key.signature(for: message)
    } catch {
      throw PlatformError.SigningFailed
    }
  }

  private func signer(
    for purpose: IdentityPurposeRequest, making: Bool
  ) throws(PlatformError) -> MLDSA65.PrivateKey {
    guard let account = try Self.account(for: purpose) else { return root }
    let key = lock.withLock {
      Result { () throws(KeychainKeyError) in
        do throws(KeychainKeyError) {
          return try storedKey(account)
        } catch .missing where making {
          return try makeKey(account)
        }
      }
    }
    guard case .success(let key) = key else { throw .Unavailable }
    return key
  }

  /// `nil` for the root key.
  private static func account(for purpose: IdentityPurposeRequest) throws(PlatformError)
    -> String?
  {
    let groupId = purpose.groupId.map { String(format: "%02x", $0) }.joined()
    switch (purpose.kind, purpose.groupId.count) {
    case (.root, 0), (.relay, 0): return nil
    case (.mls, 0): return mlsAccount
    case (.groupCapability, 32): return groupAccount(groupId, "capability")
    case (.groupRecovery, 32): return groupAccount(groupId, "recovery")
    default: throw .InvalidOutput
    }
  }

  private static func groupAccount(_ groupId: String, _ suffix: String) -> String {
    "\(groupPrefix)\(groupId).\(suffix).mldsa65.seed"
  }

  /// Call with `lock` held.
  private func storedKey(_ account: String) throws(KeychainKeyError) -> MLDSA65.PrivateKey {
    if let key = scoped[account] { return key }
    let key = try Self.key(from: location.scoped(account).read())
    scoped[account] = key
    return key
  }

  /// Call with `lock` held. The key is used only once it reads back.
  private func makeKey(_ account: String) throws(KeychainKeyError) -> MLDSA65.PrivateKey {
    try location.scoped(account).add(
      random32Bytes(),
      protection: [
        kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly
      ])
    return try storedKey(account)
  }

  private static func key(from seed: Data) throws(KeychainKeyError) -> MLDSA65.PrivateKey {
    guard seed.count == 32,
      let key = try? MLDSA65.PrivateKey(seedRepresentation: seed, publicKey: nil)
    else { throw .failed(errSecDecode) }
    return key
  }
}
