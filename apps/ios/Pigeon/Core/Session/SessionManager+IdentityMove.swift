import Foundation
import PigeonClientSDK

extension SessionManager {
  /// The notification extension takes each envelope off the relay once it is
  /// stored, so a stored envelope is the only copy. The extension stops and the
  /// engine takes everything before its state is exported; from then on the
  /// relay keeps mail for the other phone.
  func prepareIdentityMoveArchive(transferID: UUID) async throws -> IdentityMoveArchive {
    guard isUnlocked, isPersistenceHealthy, !isIdentityMoveFrozen, let engine
    else { throw GroupMessagingError.unavailable }
    do {
      try background?.disable(for: engine)
      try recordEngineEvents()
      freezeForIdentityMove()
      await connections?.settle()
      // The relays had until now to hand over mail, and it must reach history
      // here, since the other phone starts without it.
      try recordEngineEvents()
      guard isIdentityMoveFrozen, persist() else {
        throw SessionPersistenceError.unreadableStore
      }
      return try IdentityMoveArchive(
        transferID: transferID,
        rootSeed: identity.rootSeed,
        scopedKeySeeds: CoreIdentityProvider.exportStoredScopedKeys(),
        engineState: try engine.exportState(),
        appState: persistence.exportIdentityMoveState(),
        relayURLs: RelaySettings.urls().map(\.absoluteString),
        disabledRelayURLs: RelaySettings.entries().filter { !$0.enabled }
          .map(\.url.absoluteString))
    } catch {
      if isIdentityMoveFrozen { cancelIdentityMove() } else { updateBackground() }
      throw error
    }
  }

  func freezeForIdentityMove() {
    isIdentityMoveFrozen = true
    applyConnectivity()
  }

  /// Gives this phone its identity back. The copy the other phone holds can
  /// never run without this phone's signed retirement.
  func cancelIdentityMove() {
    guard isIdentityMoveFrozen else { return }
    isIdentityMoveFrozen = false
    guard let engine else {
      Task {
        do { try await restartEngine() } catch { note(.coreUnavailable) }
      }
      return
    }
    do { try engine.cancelExport() } catch { note(.coreUnavailable) }
    applyConnectivity()
  }
}
