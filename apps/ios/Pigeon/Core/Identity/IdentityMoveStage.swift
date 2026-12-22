import CryptoKit
import Darwin
import Foundation

/// Destination journal. Identity seeds remain in ThisDeviceOnly Keychain slots;
/// the checkpoint and app metadata are sealed under a random staged vault key.
struct IdentityMoveStage {
  enum StageError: Error {
    case unavailable
    case invalidState
    case storageFailed
    case invalidReceipt
  }

  /// Markers staged before post-quantum Pigeon have no version and hold an
  /// Ed25519 root seed.
  private static let markerVersion: UInt32 = 2

  private struct Marker: Codable {
    var formatVersion: UInt32?
    let transferID: UUID
    let archiveDigest: Data
    let scopedAccounts: [String]
    var retirementSignature: Data?
    var activated: Bool
  }

  private struct Payload: Codable {
    /// From a phone on a version before 2.6.
    let checkpoint: PersistedCoreCheckpoint?
    let engineState: Data?
    let appState: PersistedState
    let relayURLs: [String]
    let scopedAccounts: [String]
    /// Absent from a payload staged by a build before it.
    let droppedRelays: DroppedRelays?
    // swiftlint:disable discouraged_optional_collection
    /// Absent from a payload staged by a build before it.
    let disabledRelayURLs: [String]?
    // swiftlint:enable discouraged_optional_collection
  }

  private static let rootAccount = "identity-move.stage.root"
  private static let vaultAccount = "identity-move.stage.vault"
  private static let scopedPrefix = "identity-move.stage."
  private let markerURL: URL
  private let rootStore: any KeyStore
  private let vaultStore: any KeyStore

  init() throws {
    let base = try FileManager.default.url(
      for: .applicationSupportDirectory, in: .userDomainMask,
      appropriateFor: nil, create: true)
    markerURL = base.appendingPathComponent("pigeon.identity-move.marker")
    rootStore = KeychainStore(account: Self.rootAccount)
    vaultStore = KeychainStore(account: Self.vaultAccount)
  }

  var isPending: Bool { FileManager.default.fileExists(atPath: markerURL.path) }

  func pendingTransferID() throws -> UUID? {
    guard isPending else { return nil }
    return try readMarker().transferID
  }

  func hasRetirementReceipt() throws -> Bool {
    guard isPending else { return false }
    return try readMarker().retirementSignature != nil
  }

  func stagedDigest(for transferID: UUID) throws -> Data? {
    guard isPending else { return nil }
    let marker = try readMarker()
    guard marker.transferID == transferID else { throw StageError.invalidState }
    return marker.archiveDigest
  }

  func stage(_ archive: IdentityMoveArchive, digest: Data) throws {
    guard !isPending, digest.count == SHA256.byteCount,
      !IdentityManager.hasContainerEvidence,
      try !IdentityManager.storedIdentityExists()
    else { throw StageError.invalidState }
    let keyData = SymmetricKey(size: .bits256).withUnsafeBytes { Data($0) }
    let key = SymmetricKey(data: keyData)
    let store = EncryptedStore(key: key, url: payloadURL)
    let payload = Payload(
      checkpoint: archive.checkpoint, engineState: archive.engineState,
      appState: archive.appState,
      relayURLs: archive.relayURLs, scopedAccounts: archive.scopedKeySeeds.keys.sorted(),
      droppedRelays: archive.droppedRelays, disabledRelayURLs: archive.disabledRelayURLs)
    do {
      try rootStore.set(archive.rootSeed, accessibility: .whenUnlocked)
      try vaultStore.set(keyData, accessibility: .whenUnlocked)
      for (account, seed) in archive.scopedKeySeeds {
        try KeychainStore(account: Self.scopedPrefix + account)
          .set(seed, accessibility: .whenUnlocked)
      }
      guard store.save(payload),
        let saved = try store.load(Payload.self),
        saved.checkpoint?.sha256 == archive.checkpoint?.sha256,
        saved.engineState == archive.engineState,
        try rootStore.get() == archive.rootSeed,
        try vaultStore.get() == keyData
      else { throw StageError.storageFailed }
      try synchronize(payloadURL)
      try writeMarker(
        Marker(
          formatVersion: Self.markerVersion,
          transferID: archive.transferID,
          archiveDigest: digest, scopedAccounts: payload.scopedAccounts,
          retirementSignature: nil, activated: false))
    } catch {
      try? cleanup(accounts: payload.scopedAccounts)
      throw error
    }
  }

  func acceptRetirement(transferID: UUID, digest: Data, signature: Data) throws {
    var marker = try readMarker()
    guard marker.transferID == transferID, marker.archiveDigest == digest,
      marker.retirementSignature == nil,
      let root = try rootStore.get(),
      let key = Self.rootPublicKey(seed: root)
    else { throw StageError.invalidState }
    guard
      Self.isValidRetirement(
        signature: signature, publicKey: key, transferID: transferID, digest: digest)
    else { throw StageError.invalidReceipt }
    marker.retirementSignature = signature
    try writeMarker(marker)
  }

  /// Idempotent after the signed receipt is durable. Startup calls this before
  /// constructing any identity or session services after an interrupted import.
  func activate() throws {
    var marker = try readMarker()
    if marker.activated {
      try cleanup(accounts: marker.scopedAccounts)
      return
    }
    guard let signature = marker.retirementSignature,
      let root = try rootStore.get(),
      let rootKey = Self.rootPublicKey(seed: root),
      Self.isValidRetirement(
        signature: signature, publicKey: rootKey, transferID: marker.transferID,
        digest: marker.archiveDigest),
      let keyData = try vaultStore.get(), keyData.count == 32
    else { throw StageError.invalidState }
    let key = SymmetricKey(data: keyData)
    let sourceStore = EncryptedStore(key: key, url: payloadURL)
    guard let payload = try sourceStore.load(Payload.self),
      payload.checkpoint?.isIntact ?? (payload.engineState != nil),
      payload.scopedAccounts.allSatisfy(CoreIdentityProvider.isScopedIdentityAccount)
    else { throw StageError.invalidState }
    try promotePayload(payload, key: key)
    try promoteKeys(payload.scopedAccounts, root: root, vaultKey: keyData)
    RelaySettings.setEntries(
      Self.relayEntries(
        enabled: payload.relayURLs, disabled: payload.disabledRelayURLs ?? []))
    RelaySettings.droppedRelays = payload.droppedRelays ?? DroppedRelays()
    CoreCheckpointStore.markCheckpointCreated()
    IdentityManager.markContainerInitialized()
    marker.activated = true
    try writeMarker(marker)
    try cleanup(accounts: payload.scopedAccounts)
  }

  private var payloadURL: URL {
    markerURL.deletingLastPathComponent()
      .appendingPathComponent("pigeon.identity-move.payload")
  }

  private func readMarker() throws -> Marker {
    guard isPending else { throw StageError.invalidState }
    return try PropertyListDecoder().decode(
      Marker.self,
      from: Data(contentsOf: markerURL))
  }

  private func writeMarker(_ marker: Marker) throws {
    let encoder = PropertyListEncoder()
    encoder.outputFormat = .binary
    try encoder.encode(marker).write(
      to: markerURL,
      options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
    try synchronize(markerURL)
  }

  private func synchronize(_ url: URL) throws {
    let handle = try FileHandle(forWritingTo: url)
    try handle.synchronize()
    try handle.close()
    let directory = open(url.deletingLastPathComponent().path, O_RDONLY)
    guard directory >= 0 else { throw StageError.storageFailed }
    defer { close(directory) }
    guard fsync(directory) == 0 else { throw StageError.storageFailed }
  }

  private func cleanup(accounts: [String]) throws {
    for account in accounts {
      try KeychainStore(account: Self.scopedPrefix + account).delete()
    }
    try rootStore.delete()
    try vaultStore.delete()
    guard EncryptedStore(key: SymmetricKey(size: .bits256), url: payloadURL).wipe()
    else { throw StageError.storageFailed }
    if isPending { try FileManager.default.removeItem(at: markerURL) }
  }
}

extension IdentityMoveStage {
  private func promotePayload(_ payload: Payload, key: SymmetricKey) throws {
    // Write the moved state and metadata under the target DEK, then promote keys.
    // The marker blocks normal startup across every partial write.
    let appStore = EncryptedStore(key: key)
    let coreStore = appStore.companion(suffix: CoreCheckpointStore.companionSuffix)
    let movedStore = appStore.companion(suffix: MovedEngineState.companionSuffix)
    guard SessionPersistence.wipeEngine(appStore.engineDirectory), coreStore.wipe(),
      movedStore.wipe(), appStore.save(payload.appState),
      try appStore.load(PersistedState.self) != nil
    else { throw StageError.storageFailed }
    let appURL = markerURL.deletingLastPathComponent()
      .appendingPathComponent("pigeon.store")
    try synchronize(appURL)
    if let checkpoint = payload.checkpoint {
      guard coreStore.save(checkpoint),
        try coreStore.load(PersistedCoreCheckpoint.self)?.sha256 == checkpoint.sha256
      else { throw StageError.storageFailed }
      try synchronize(appURL.appendingPathExtension("core"))
    } else if let state = payload.engineState {
      guard movedStore.save(MovedEngineState(state: state)),
        try movedStore.load(MovedEngineState.self)?.state == state
      else { throw StageError.storageFailed }
      try synchronize(appURL.appendingPathExtension("moved"))
    }
  }

  private func promoteKeys(_ accounts: [String], root: Data, vaultKey: Data) throws {
    try CoreIdentityProvider.deleteStoredScopedKeys()
    for account in accounts {
      let staged = KeychainStore(account: Self.scopedPrefix + account)
      guard let seed = try staged.get(), seed.count == 32 else {
        throw StageError.invalidState
      }
      let active = KeychainStore(account: account)
      try active.set(seed, accessibility: .whenUnlocked)
      guard try active.get() == seed else { throw StageError.storageFailed }
    }
    try IdentityManager.installRoot(seed: root)
    try IdentityManager.deleteClassicalRoot()
    try Vault.replaceStoredKeyAfterCleanSlate(with: vaultKey)
  }
}

extension IdentityMoveStage {
  /// The relay list the moved identity starts with on this phone.
  static func relayEntries(enabled: [String], disabled: [String]) -> [RelayEntry] {
    let urls = { (strings: [String]) in strings.compactMap(URL.init(string:)) }
    return urls(enabled).map { RelayEntry(url: $0, enabled: true) }
      + urls(disabled).map { RelayEntry(url: $0, enabled: false) }
  }

  init(markerURL: URL, rootStore: any KeyStore, vaultStore: any KeyStore) {
    self.markerURL = markerURL
    self.rootStore = rootStore
    self.vaultStore = vaultStore
  }

  static func isClassicalMarker(_ data: Data) throws -> Bool {
    try PropertyListDecoder().decode(Marker.self, from: data).formatVersion == nil
  }

  /// A move staged with classical keys can never finish: this build refuses
  /// classical move payloads and receipts.
  func isClassical() throws -> Bool {
    guard isPending else { return false }
    return try Self.isClassicalMarker(Data(contentsOf: markerURL))
  }

  /// Run only by the user's confirmed upgrade. Discards the staged classical
  /// identity even if the old phone already retired it.
  func discardIfClassical() throws {
    guard try isClassical() else { return }
    try cleanup(accounts: readMarker().scopedAccounts)
  }

  func discardUnretired() throws {
    guard isPending else { return }
    let marker = try readMarker()
    guard marker.retirementSignature == nil else { throw StageError.invalidState }
    try cleanup(accounts: marker.scopedAccounts)
  }

  static func retirementMessage(transferID: UUID, digest: Data) -> Data {
    Data("pigeon.identity-move.retired.v2".utf8)
      + Data(transferID.uuidString.lowercased().utf8) + digest
  }

  static func isValidRetirement(
    signature: Data, publicKey: Data, transferID: UUID, digest: Data
  ) -> Bool {
    guard let key = try? MLDSA65.PublicKey(rawRepresentation: publicKey) else { return false }
    return key.isValidSignature(
      signature, for: retirementMessage(transferID: transferID, digest: digest))
  }

  private static func rootPublicKey(seed: Data) -> Data? {
    guard seed.count == 32,
      let key = try? MLDSA65.PrivateKey(seedRepresentation: seed, publicKey: nil)
    else { return nil }
    return key.publicKey.rawRepresentation
  }

}
