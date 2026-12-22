import CryptoKit
import Foundation

enum IdentityMoveArchiveError: Error, Equatable {
  case invalidArchive
  case oversizedArchive
}

/// An in-memory move payload. The channel encrypts it; destination identity
/// seeds go to Keychain slots and the checkpoint is sealed under a staged DEK.
struct IdentityMoveArchive: Codable {
  /// Version 1 carried an Ed25519 root seed and is refused. Version 2 carries
  /// the core checkpoint of an app from before 2.6.
  static let checkpointVersion: UInt32 = 2
  static let version: UInt32 = 3
  static let maximumEncodedBytes = 96 * 1024 * 1024

  let formatVersion: UInt32
  let transferID: UUID
  let rootSeed: Data
  let scopedKeySeeds: [String: Data]
  /// Version 2 only.
  let checkpoint: PersistedCoreCheckpoint?
  /// Version 3 only: what `MessagingClient.exportState` returned.
  let engineState: Data?
  let appState: PersistedState
  let relayURLs: [String]
  /// The relays the old phone stopped advertising but still reads, so mail a
  /// contact left there before applying the move is drained on the new phone,
  /// and any relay change still owed to contacts is announced from it. Version
  /// 3 carries these in the engine's state.
  let droppedRelays: DroppedRelays?
  // swiftlint:disable discouraged_optional_collection
  /// Relays in the old phone's list that the user turned off, so the new
  /// phone keeps them off instead of turning the recommended relay back on.
  /// An archive from a build before this field decodes it as nil.
  let disabledRelayURLs: [String]?
  // swiftlint:enable discouraged_optional_collection

  init(
    transferID: UUID, rootSeed: Data, scopedKeySeeds: [String: Data],
    engineState: Data, appState: PersistedState,
    relayURLs: [String], disabledRelayURLs: [String]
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
    self.checkpoint = nil
    self.engineState = engineState
    self.appState = state
    self.relayURLs = relayURLs.map(Self.movable)
    self.droppedRelays = nil
    self.disabledRelayURLs = disabledRelayURLs.map(Self.movable)
    try validate()
  }

  nonisolated private static func movable(_ relayURL: String) -> String {
    URL(string: relayURL).flatMap(RelayURL.movable)?.absoluteString ?? relayURL
  }

  private static func areRelayURLs(_ urls: [String]) -> Bool {
    urls.count <= RelayURL.maximumCount
      && urls.allSatisfy { URL(string: $0).map(RelayURL.isValid) == true }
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

  private var carriesOneState: Bool {
    switch formatVersion {
    case Self.checkpointVersion:
      engineState == nil && checkpoint?.isIntact == true
    case Self.version:
      checkpoint == nil && engineState?.isEmpty == false
    default: false
    }
  }

  private func validate() throws {
    guard carriesOneState, rootSeed.count == 32,
      appState.conversations.isEmpty,
      appState.groupConversations.values.allSatisfy(\.messages.isEmpty),
      scopedKeySeeds.allSatisfy({ account, seed in
        CoreIdentityProvider.isScopedIdentityAccount(account) && seed.count == 32
      }),
      Self.areRelayURLs(relayURLs),
      Self.areRelayURLs((droppedRelays?.relays ?? []).map(\.url.absoluteString)),
      Self.areRelayURLs(disabledRelayURLs ?? [])
    else { throw IdentityMoveArchiveError.invalidArchive }
  }
}

extension PersistedCoreCheckpoint {
  private static let maximumMovedBytes = 64 * 1024 * 1024

  var isIntact: Bool {
    generation > 0 && sha256 == Data(SHA256.hash(data: bytes))
      && bytes.count <= Self.maximumMovedBytes
  }
}
