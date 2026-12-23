import Foundation
import PigeonClientSDK

/// Opens the engine for an unlocked store, moving an earlier version's state
/// into it the first time.
@MainActor
struct EngineLauncher {
  let session: SessionManager
  let store: EncryptedStore
  let identity: CoreIdentityProvider

  func open() async throws -> any MessagingClientProtocol {
    let checkpoints = CoreCheckpointStore(appStore: store)
    let vault = try store.engineVault(identity: identity, checkpoints: checkpoints)
    let engine: MessagingClient
    switch try vault.nextStep() {
    case .open:
      engine = try await Self.offMain { try vault.open() }
    case .create:
      let name = session.myName
      let relays = AppState.usable(RelaySettings.urls())
      engine = try await Self.offMain { try vault.create(name: name, relays: relays) }
    case .importMoved: engine = try await Self.offMain { try vault.importMoved() }
    case .importApp:
      session.isMovingToEngine = true
      defer { session.isMovingToEngine = false }
      // Lets the unlock screen say what is happening before the work starts.
      await Task.yield()
      try EngineHandover(session: session, identity: identity, checkpoints: checkpoints).run()
      let state = AppState(session.importSource, now: Date())
      engine = try await Self.offMain { try vault.importApp(state) }
    }
    if store.isDefaultStore { CoreCheckpointStore.markCheckpointCreated() }
    do {
      try EarlierState.delete(beside: store)
    } catch {
      session.note(.leftoversNotDeleted)
    }
    return engine
  }

  /// The vault's calls block, some for seconds.
  private static func offMain(
    _ work: @escaping @Sendable () throws -> MessagingClient
  ) async throws -> MessagingClient {
    try await Task.detached(priority: .userInitiated, operation: work).value
  }
}

extension SessionManager {
  var importSource: EngineImportSource {
    EngineImportSource(
      name: myName, relays: RelaySettings.urls(), dropped: RelaySettings.droppedRelays,
      contacts: contacts, blocked: blockedContacts,
      groupFormerRelays: groupConversations.values.flatMap { $0.formerRelays?.urls ?? [] },
      ownMemberID: myID)
  }
}
