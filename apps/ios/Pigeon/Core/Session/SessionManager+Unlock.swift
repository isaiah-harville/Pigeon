import Foundation
import PigeonClientSDK

/// From an unlocked store to a running engine.
extension SessionManager {
  /// Loads history, then opens the engine. The app stays on the unlock screen
  /// until both are ready, and a failure leaves everything as it was, to be
  /// tried again.
  func attachStore(_ store: EncryptedStore) async throws {
    isIdentityMoveFrozen = try makeSourceMoveJournal().requiresSourceFreeze(identity: identity)
    mediaStore = store.mediaStore()
    attachedStore = store
    restoreLoadedState(try persistence.attach(store))
    failInterruptedUploads()
    if !isIdentityMoveFrozen { try await startEngine() }
    isUnlocked = true
    if !isIdentityMoveFrozen { engineDidStart() }
  }

  private func startEngine() async throws {
    guard let attachedStore else { throw SessionPersistenceError.unreadableStore }
    RelaySettings.removeSignIns()
    let opened = try await openEngine(self, attachedStore)
    engine = opened
    do {
      // A crash after exporting left no other phone able to run the copy.
      if try opened.isExported() { try opened.cancelExport() }
      try catchUp(opened)
    } catch {
      releaseEngine()
      throw error
    }
  }

  /// Everything the engine already holds reaches history before a relay
  /// connects.
  private func catchUp(_ engine: any MessagingClientProtocol) throws {
    do {
      try background?.receive(into: engine)
    } catch {
      note(.spoolUnreadable)
    }
    try recordEngineEvents()
    try refreshFromEngine()
    blockWhoeverTheEngineMissed()
    try finishGroupSends()
    guard purgeExpiredIncomingRequests(now: Date()), persist() else {
      throw SessionPersistenceError.unreadableStore
    }
    pruneMedia()
    Self.clearViewingCopies()
  }

  private func engineDidStart() {
    guard let engine else { return }
    let connections = EngineConnections(engine: engine)
    connections.onChange = { [weak self] changed in self?.connectionsChanged(changed) }
    self.connections = connections
    listen(to: engine)
    adoptPushRegistrations()
    incompatibleRelayURLs.formIntersection(RelaySettings.urls())
    applyConnectivity()
    recheckIncompatibleRelays()
    preloadGroupSigningKeys()
    expireStaleDeliveries(now: Date())
    reconcileDeliveryStatuses(now: Date())
  }

  /// Opens the engine again once a cancelled move gives this phone its
  /// identity back.
  func restartEngine() async throws {
    guard engine == nil, isUnlocked else { return }
    try await startEngine()
    engineDidStart()
  }

  /// Ends the engine and every use of it. The vault can then be opened again.
  func releaseEngine() {
    engineUpdates?.cancel()
    engineUpdates = nil
    connections = nil
    engine?.close()
    engine = nil
    relayStatuses = []
  }

  func preloadGroupSigningKeys() {
    coreIdentityProvider?.preloadScopedKeys(groupIDs: groups.map(\.groupID))
  }
}
