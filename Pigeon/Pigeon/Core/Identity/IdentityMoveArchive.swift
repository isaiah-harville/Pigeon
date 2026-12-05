import CryptoKit
import Foundation

enum IdentityMoveArchiveError: Error, Equatable {
  case invalidArchive
  case oversizedArchive
}

/// An in-memory move payload. The channel encrypts it; destination identity
/// seeds go to Keychain slots and the checkpoint is sealed under a staged DEK.
struct IdentityMoveArchive: Codable {
  /// Version 1 carried an Ed25519 root seed and is refused.
  static let version: UInt32 = 2
  static let maximumEncodedBytes = 96 * 1024 * 1024
  static let maximumDroppedRelays = 64
  static let maximumDisabledRelays = 64

  let formatVersion: UInt32
  let transferID: UUID
  let rootSeed: Data
  let scopedKeySeeds: [String: Data]
  let checkpoint: PersistedCoreCheckpoint
  let appState: PersistedState
  let relayURLs: [String]
  /// The relays the old phone stopped advertising but still reads, so mail a
  /// contact left there before applying the move is drained on the new phone,
  /// and any relay change still owed to contacts is announced from it. An
  /// archive from a build before this field has none, and decodes as nil.
  let droppedRelays: DroppedRelays?
  // swiftlint:disable discouraged_optional_collection
  /// Relays in the old phone's list that the user turned off, so the new
  /// phone keeps them off instead of turning the recommended relay back on.
  /// An archive from a build before this field decodes it as nil.
  let disabledRelayURLs: [String]?
  // swiftlint:enable discouraged_optional_collection

  init(
    transferID: UUID, rootSeed: Data, scopedKeySeeds: [String: Data],
    checkpoint: PersistedCoreCheckpoint, appState: PersistedState,
    relayURLs: [String], disabledRelayURLs: [String], droppedRelays: DroppedRelays
  ) throws {
    var state = appState
    state.conversations.removeAll()
    state.groupConversations = state.groupConversations.mapValues { conversation in
      var withoutHistory = conversation
      withoutHistory.messages.removeAll()
      return withoutHistory
    }
    self.formatVersion = Self.version
    self.transferID = transferID
    self.rootSeed = rootSeed
    self.scopedKeySeeds = scopedKeySeeds
    self.checkpoint = checkpoint
    self.appState = state
    self.relayURLs = relayURLs
    self.droppedRelays = droppedRelays
    self.disabledRelayURLs = disabledRelayURLs
    try validate()
  }

  func encode() throws -> Data {
    let encoder = PropertyListEncoder()
    encoder.outputFormat = .binary
    let bytes = try encoder.encode(self)
    guard bytes.count <= Self.maximumEncodedBytes else {
      throw IdentityMoveArchiveError.oversizedArchive
    }
    return bytes
  }

  static func decode(_ bytes: Data) throws -> Self {
    guard bytes.count <= maximumEncodedBytes else {
      throw IdentityMoveArchiveError.oversizedArchive
    }
    let archive = try PropertyListDecoder().decode(Self.self, from: bytes)
    try archive.validate()
    return archive
  }

  private func validate() throws {
    guard formatVersion == Self.version, rootSeed.count == 32,
      checkpoint.generation > 0,
      checkpoint.sha256 == Data(SHA256.hash(data: checkpoint.bytes)),
      checkpoint.bytes.count <= 64 * 1024 * 1024,
      appState.conversations.isEmpty,
      appState.groupConversations.values.allSatisfy(\.messages.isEmpty),
      scopedKeySeeds.allSatisfy({ account, seed in
        CoreIdentityProvider.isScopedIdentityAccount(account) && seed.count == 32
      }),
      relayURLs.count <= 8,
      relayURLs.allSatisfy(Self.isRelayURL),
      (droppedRelays?.relays.count ?? 0) <= Self.maximumDroppedRelays,
      (droppedRelays?.relays ?? []).allSatisfy({ Self.isRelayURL($0.url.absoluteString) }),
      (disabledRelayURLs?.count ?? 0) <= Self.maximumDisabledRelays,
      (disabledRelayURLs ?? []).allSatisfy(Self.isRelayURL)
    else { throw IdentityMoveArchiveError.invalidArchive }
  }

  nonisolated private static func isRelayURL(_ value: String) -> Bool {
    guard let url = URL(string: value),
      let scheme = url.scheme?.lowercased(),
      scheme == "ws" || scheme == "wss",
      url.host?.isEmpty == false, url.user == nil, url.password == nil
    else { return false }
    return true
  }
}
