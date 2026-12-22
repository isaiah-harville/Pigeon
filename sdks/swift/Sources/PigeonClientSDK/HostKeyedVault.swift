// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation

/// A client's storage when the app holds its keys: the vault key from
/// `KeychainVaultKey`, and the identity keys in `KeychainIdentity` or the
/// app's own `PlatformIdentity`.
///
/// Its calls block, so make them off the main actor.
public struct HostKeyedVault {
  private let storage: URL
  private let config: HostKeysConfig
  private let identity: any PlatformIdentity

  /// `vaultKey` is 32 random bytes. `relayCA` is the path of a PEM file, for
  /// relays behind a private CA only.
  public init(
    storage: URL, vaultKey: Data, identity: any PlatformIdentity, relayCA: String? = nil
  ) {
    self.storage = storage
    self.config = HostKeysConfig(
      storageDir: storage.path, vaultKey: vaultKey, relayCaFile: relayCA)
    self.identity = identity
  }

  /// Whether there is a vault to `open`.
  public var exists: Bool { messagingIdentityExists(storageDir: storage.path) }

  public func create(name: String, relays: [String]) throws -> MessagingClient {
    try prepareStorage()
    return ready(
      try .createWithHostKeys(config: config, identity: identity, name: name, relays: relays))
  }

  public func open() throws -> MessagingClient {
    try prepareStorage()
    return ready(try .openWithHostKeys(config: config, identity: identity))
  }

  /// Moves an app that ran the messaging core itself onto the SDK, and ends
  /// that core client for good. See `MessagingClient.importApp`. If it throws,
  /// or the app crashes, and `exists` is still false, call it again.
  public func importApp(from checkpoints: any CheckpointStore, state: AppState) throws
    -> MessagingClient
  {
    try prepareStorage()
    return ready(
      try .importApp(
        config: config, identity: identity, checkpoints: checkpoints, state: state))
  }

  /// Makes the client another device exported with `exportState`. Install the
  /// identity keys that device moved first. If it throws, or the app crashes,
  /// and `exists` is still false, call it again.
  public func importState(_ state: Data) throws -> MessagingClient {
    try prepareStorage()
    return ready(
      try .importStateWithHostKeys(config: config, identity: identity, state: state))
  }

  /// A running client writes while the screen is locked, so its files must
  /// stay writable then. They are sealed under the vault key either way.
  private func prepareStorage() throws {
    var attributes: [FileAttributeKey: Any] = [:]
    #if os(iOS)
      attributes[.protectionKey] = FileProtectionType.completeUntilFirstUserAuthentication
    #endif
    let files = FileManager.default
    if files.fileExists(atPath: storage.path) {
      try files.setAttributes(attributes, ofItemAtPath: storage.path)
    } else {
      try files.createDirectory(
        at: storage, withIntermediateDirectories: true, attributes: attributes)
    }
  }

  /// Reads the keys the client's groups need while the phone is unlocked.
  private func ready(_ client: MessagingClient) -> MessagingClient {
    if let keychain = identity as? KeychainIdentity {
      keychain.preload(groupIds: (try? client.groups().map(\.groupId)) ?? [])
    }
    return client
  }
}
