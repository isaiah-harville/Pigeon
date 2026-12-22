import Foundation
import PigeonClientSDK
import PigeonFFI

extension SessionManager {
  /// The notification extension acknowledges each envelope once it is spooled,
  /// so a spooled envelope is the only copy. The spool is sealed and drained before
  /// the checkpoint is exported; from then on the relay keeps new mail for the
  /// new phone.
  func prepareIdentityMoveArchive(transferID: UUID) throws -> IdentityMoveArchive {
    guard isUnlocked, isPersistenceHealthy, !isIdentityMoveFrozen, let coreCheckpointStore
    else { throw PlatformError.Unavailable }
    do {
      try drainSpoolForMove()
      freezeForIdentityMove()
      guard persist() else { throw SessionPersistenceError.unreadableStore }
      guard let checkpoint = try coreCheckpointStore.load() else {
        throw PlatformError.Unavailable
      }
      return try IdentityMoveArchive(
        transferID: transferID,
        rootSeed: identity.rootSeed,
        scopedKeySeeds: CoreIdentityProvider.exportStoredScopedKeys(),
        checkpoint: PersistedCoreCheckpoint(
          generation: checkpoint.generation, bytes: checkpoint.bytes,
          sha256: checkpoint.sha256),
        appState: persistence.exportIdentityMoveState(),
        relayURLs: RelaySettings.urls().map(\.absoluteString),
        disabledRelayURLs: RelaySettings.entries().filter { !$0.enabled }
          .map(\.url.absoluteString),
        droppedRelays: RelaySettings.droppedRelays)
    } catch {
      thawAfterIdentityMove()
      throw error
    }
  }

  func freezeForIdentityMove() {
    isIdentityMoveFrozen = true
    applyConnectivity()
    publishSpoolConfiguration()
  }

  func cancelIdentityMove() {
    guard isIdentityMoveFrozen else { return }
    thawAfterIdentityMove()
  }

  private func thawAfterIdentityMove() {
    isIdentityMoveFrozen = false
    applyConnectivity()
    resumeSpool()
  }

  private func drainSpoolForMove() throws {
    guard let mailboxSpool else { return }
    try mailboxSpool.seal()
    drainMailboxSpool()
    guard try mailboxSpool.isEmpty else { throw PlatformError.Unavailable }
  }
}
