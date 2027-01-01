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
    cloudHistory?.load(beside: store)
    history = nil
    restoreLoadedState(try persistence.attach(store))
    if isIdentityMoveFrozen {
      if persistence.messagesMoved { try await openHistoryAlone(in: store) }
      failInterruptedUploads()
    } else {
      try await startEngine()
    }
    isUnlocked = true
    if !isIdentityMoveFrozen { engineDidStart() }
  }

  private func startEngine() async throws {
    guard let attachedStore else { throw SessionPersistenceError.unreadableStore }
    RelaySettings.removeSignIns()
    releaseEngine()
    let moves = !persistence.messagesMoved
    isMovingToEngine = moves && hasMessages
    defer { isMovingToEngine = false }
    if isMovingToEngine { await Task.yield() }
    if moves { try forgetUnfinishedMove(in: attachedStore) }
    let opened = try await openEngine(self, attachedStore)
    do {
      if try opened.isExported() { try opened.cancelExport() }
      try await openHistory(of: opened, moves: moves)
      engine = opened
      failInterruptedUploads()
      try catchUp(opened)
    } catch {
      opened.close()
      releaseEngine()
      throw error
    }
  }

  private var hasMessages: Bool {
    !conversationStore.conversations.isEmpty
      || groupConversations.values.contains { !$0.messages.isEmpty }
  }

  /// The store still has every message, so what an attempt that was cut short
  /// left in the client's history goes, and the move starts again. A save that
  /// was cut short may already be the one that ends the move.
  private func forgetUnfinishedMove(in store: EncryptedStore) throws {
    guard let directory = store.engineDirectory else {
      throw EncryptedStoreError.locationUnavailable
    }
    guard persistence.transactionIsClear() else { throw SessionPersistenceError.unreadableStore }
    try eraseMessageHistory(storageDir: directory.path)
  }

  /// Turns on the client's history on this phone and shows what it holds. The
  /// save at the end of a move is what ends it: until then the store has every
  /// message, and after it the store has none.
  private func openHistory(of opened: any MessagingClientProtocol, moves: Bool) async throws {
    let move = moves ? HistoryMove(self) : nil
    let contents = try await Task.detached(priority: .userInitiated) { [names = chatNames] in
      try opened.useHistory(option: .thisDevice)
      return try move?.run(on: opened) ?? ChatHistory.read(from: opened, names: names)
    }.value
    let history = ChatHistory(engine: opened)
    try history.follow(contents)
    self.history = history
    show(contents)
    try history.setEphemeral(ephemeralChatNames)
    guard !moves || persist() else { throw SessionPersistenceError.unreadableStore }
  }

  /// A phone whose identity moved away shows its chats and never connects.
  private func openHistoryAlone(in store: EncryptedStore) async throws {
    let opened = try await openEngine(self, store)
    do {
      try await openHistory(of: opened, moves: false)
    } catch {
      opened.close()
      throw error
    }
  }

  /// Everything the engine already holds reaches history before a relay
  /// connects.
  private func catchUp(_ engine: any MessagingClientProtocol) throws {
    if linksDevices { try engine.readLinkedDevices() }
    do {
      try background?.receive(into: engine)
    } catch {
      note(.spoolUnreadable)
    }
    try recordEngineEvents()
    try refreshFromEngine()
    blockWhoeverTheEngineMissed()
    try finishGroupSends()
    guard purgeExpiredIncomingRequests(now: clock()), persist() else {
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
    expireStaleDeliveries(now: clock())
    reconcileDeliveryStatuses(now: clock())
    cloudHistory?.start(engine, in: self)
  }

  /// Opens the engine again once a cancelled move gives this phone its
  /// identity back.
  func restartEngine() async throws {
    guard engine == nil, isUnlocked else { return }
    try await startEngine()
    engineDidStart()
  }

  /// Ends the engine and every use of it. The vault can then be opened again.
  /// What is shown stays under `history` until another engine opens, so a save
  /// that changes no message still lands and any other fails.
  func releaseEngine() {
    sendingTime.giveBack()
    engineUpdates?.cancel()
    engineUpdates = nil
    connections = nil
    cloudHistory?.stop()
    engine?.close()
    engine = nil
    history?.engine.close()
    relayStatuses = []
  }

  func preloadGroupSigningKeys() {
    coreIdentityProvider?.preloadScopedKeys(groupIDs: groups.map(\.groupID))
  }
}
