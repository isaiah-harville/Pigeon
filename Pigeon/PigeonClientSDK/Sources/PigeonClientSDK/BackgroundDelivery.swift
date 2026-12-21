// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import Security

/// Receiving while iOS suspends the app. The app and its notification
/// service extension share `directory`, in their app group container, and a
/// Keychain item holding the root seed. On each push the extension calls
/// `drain`, which moves the mailbox into the directory's spool and never
/// opens the vault. The app calls `receiveSpooled` before `start`.
public struct BackgroundDelivery: Sendable {
  public struct Failure: Error, CustomStringConvertible {
    public let status: OSStatus
    public var description: String {
      let reason = SecCopyErrorMessageString(status, nil) as String? ?? "unknown error"
      return "the Keychain refused the Pigeon root seed (OSStatus \(status): \(reason))"
    }
  }

  private static let seedAccount = "pigeon.wake.root-seed"

  public let directory: URL
  private let keychainService: String
  private let keychainAccessGroup: String?

  /// `keychainAccessGroup` must be shared by the app and its extension only.
  /// Pass `nil` where there is no extension, such as in tests.
  public init(directory: URL, keychainService: String, keychainAccessGroup: String?) {
    self.directory = directory
    self.keychainService = keychainService
    self.keychainAccessGroup = keychainAccessGroup
  }

  /// Stores the root seed for the extension and writes the wake settings.
  /// Call it after opening the client and again after `setRelays` or
  /// `setPushToken`. The seed item stays on this device, never syncs, and is
  /// readable after the first unlock since boot, so the extension can drain
  /// while the phone is locked.
  public func enable(for client: MessagingClient) throws {
    try prepare(directory)
    try prepare(directory.appendingPathComponent("spool", isDirectory: true))
    try storeSeed(client.rootSeed())
    try client.writeWakeSettings(dir: directory.path)
  }

  /// Turns background delivery off: deletes the seed item, then applies the
  /// spool to `client` and deletes the directory. The extension acked every
  /// spooled envelope, so the spool holds the only copy. Pass `nil` only when
  /// the identity itself is being deleted and its mail with it. Throws
  /// `Unapplied`, and keeps the directory, when the client could not take
  /// every entry yet; call it again later.
  @discardableResult
  public func disable(applyingTo client: MessagingClient?) throws -> SpoolDrain {
    let status = SecItemDelete(seedQuery() as CFDictionary)
    guard status == errSecSuccess || status == errSecItemNotFound else {
      throw Failure(status: status)
    }
    guard FileManager.default.fileExists(atPath: directory.path) else {
      return SpoolDrain(applied: 0, kept: 0)
    }
    // An extension still draining finds the spool gone and acks nothing more.
    let retired = directory.deletingLastPathComponent()
      .appendingPathComponent(".\(directory.lastPathComponent)-\(UUID().uuidString)")
    try FileManager.default.moveItem(at: directory, to: retired)
    let drained: SpoolDrain
    do {
      drained = try client?.receiveSpooled(dir: retired.path) ?? SpoolDrain(applied: 0, kept: 0)
    } catch {
      try? FileManager.default.moveItem(at: retired, to: directory)
      throw error
    }
    guard drained.kept == 0 else {
      try FileManager.default.moveItem(at: retired, to: directory)
      throw Unapplied(kept: drained.kept)
    }
    try FileManager.default.removeItem(at: retired)
    return drained
  }

  /// `disable` found spooled messages the client could not apply yet, so it
  /// kept them.
  public struct Unapplied: Error, CustomStringConvertible {
    public let kept: UInt32
    public var description: String {
      "\(kept) spooled messages could not be applied yet, so background delivery stays "
        + "on for them; call disable again once the client can apply them"
    }
  }

  /// Applies what the extension spooled. Call it before `start`, and again
  /// when a notification arrives while the app is open, since the extension
  /// also runs then. The messages arrive through `nextEvent` like any other.
  @discardableResult
  public func receiveSpooled(into client: MessagingClient) throws -> SpoolDrain {
    try client.receiveSpooled(dir: directory.path)
  }

  /// Moves this user's mail from their relays into the spool, for at most
  /// `budget`. The extension calls it on each push; a `BGAppRefreshTask` may
  /// too. `nil` when the seed or the wake settings are unreadable, for
  /// example before the first unlock since boot.
  public func drain(budget: Duration = .seconds(20)) async -> WakeDrain? {
    guard let seed = try? loadSeed() else { return nil }
    let (seconds, attoseconds) = budget.components
    let budgetMs = UInt32(clamping: seconds * 1_000 + attoseconds / 1_000_000_000_000_000)
    let dir = directory.path
    return await Task.detached {
      try? drainMailboxToSpool(rootSeed: seed, dir: dir, budgetMs: budgetMs)
    }.value
  }

  private func prepare(_ directory: URL) throws {
    var attributes: [FileAttributeKey: Any] = [:]
    #if os(iOS)
      attributes[.protectionKey] = FileProtectionType.completeUntilFirstUserAuthentication
    #endif
    try FileManager.default.createDirectory(
      at: directory, withIntermediateDirectories: true, attributes: attributes)
  }

  private func storeSeed(_ seed: Data) throws {
    let attributes: [String: Any] = [
      kSecValueData as String: seed,
      kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
    ]
    let updated = SecItemUpdate(seedQuery() as CFDictionary, attributes as CFDictionary)
    if updated == errSecSuccess { return }
    guard updated == errSecItemNotFound else { throw Failure(status: updated) }
    let added = SecItemAdd(seedQuery().merging(attributes) { $1 } as CFDictionary, nil)
    guard added == errSecSuccess else { throw Failure(status: added) }
  }

  private func loadSeed() throws -> Data? {
    var request = seedQuery()
    request[kSecReturnData as String] = true
    request[kSecMatchLimit as String] = kSecMatchLimitOne
    var result: CFTypeRef?
    let status = SecItemCopyMatching(request as CFDictionary, &result)
    if status == errSecItemNotFound { return nil }
    guard status == errSecSuccess, let seed = result as? Data else {
      throw Failure(status: status)
    }
    return seed
  }

  private func seedQuery() -> [String: Any] {
    var query: [String: Any] = [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: keychainService,
      kSecAttrAccount as String: Self.seedAccount,
      kSecAttrSynchronizable as String: false,
    ]
    if let keychainAccessGroup {
      query[kSecAttrAccessGroup as String] = keychainAccessGroup
    }
    return query
  }
}

extension MessagingClient {
  /// Sets the APNs device token from
  /// `application(_:didRegisterForRemoteNotificationsWithDeviceToken:)`, or
  /// clears it with `nil`. Call `BackgroundDelivery.enable(for:)` afterwards.
  public func setPushToken(_ deviceToken: Data?) throws {
    try setPushToken(token: deviceToken.map { $0.map { String(format: "%02x", $0) }.joined() })
  }
}
