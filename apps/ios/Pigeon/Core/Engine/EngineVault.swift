import CryptoKit
import Foundation
import PigeonClientSDK

enum EngineVaultError: Error, Equatable {
  /// This phone had chats, and the files that held them are gone.
  case stateMissing
}

/// Opens the SDK's client beside the app's own store and under the same key.
/// Its calls block, so make them off the main actor.
nonisolated struct EngineVault: @unchecked Sendable {
  static let companionSuffix = ".engine"

  /// What an unlock has to do.
  enum Step: Equatable {
    case open
    /// The first unlock after updating from a version that ran the core
    /// itself, or one that a crash cut short.
    case importApp
    /// The first unlock after another phone moved here.
    case importMoved
    case create
  }

  private let vault: HostKeyedVault
  private let moved: EncryptedStore
  private let checkpoints: any CheckpointStore
  private let hadState: Bool

  /// `hadState` says whether this install ever stored messaging state.
  init(
    directory: URL, key: SymmetricKey, identity: any PlatformIdentity,
    checkpoints: any CheckpointStore, moved: EncryptedStore, hadState: Bool
  ) {
    self.moved = moved
    self.vault = HostKeyedVault(
      storage: directory, vaultKey: key.withUnsafeBytes { Data($0) }, identity: identity)
    self.checkpoints = checkpoints
    self.hadState = hadState
  }

  /// Never answers `create` for an install that had chats: that would silently
  /// replace them.
  func nextStep() throws -> Step {
    if vault.exists { return .open }
    if try moved.load(MovedEngineState.self) != nil { return .importMoved }
    if try checkpoints.load() != nil { return .importApp }
    guard !hadState else { throw EngineVaultError.stateMissing }
    return .create
  }

  func open() throws -> MessagingClient {
    let client = try vault.open()
    // The vault has it, and a second copy must never start.
    guard moved.wipe() else { throw EncryptedStoreError.unreadable }
    return client
  }

  func importMoved() throws -> MessagingClient {
    guard let state = try moved.load(MovedEngineState.self) else {
      throw EngineVaultError.stateMissing
    }
    let client = try vault.importState(state.state)
    guard moved.wipe() else { throw EncryptedStoreError.unreadable }
    return client
  }

  func create(name: String, relays: [String]) throws -> MessagingClient {
    try vault.create(name: name, relays: relays)
  }

  /// Ends the app's own core for good. It completes or leaves the old state as
  /// it was, and running it again finishes one that was cut short. Release the
  /// old core client first.
  func importApp(_ state: AppState) throws -> MessagingClient {
    try vault.importApp(from: checkpoints, state: state)
  }
}
