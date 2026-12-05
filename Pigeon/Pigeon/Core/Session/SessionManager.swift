import Foundation
import PigeonFFI

@MainActor
@Observable
final class SessionManager {

  let identity: IdentityManager
  let mesh: MeshService
  let relay: RelayTransport?

  var contacts: [Contact] = []
  let conversationStore = ConversationStore()
  var ephemeralContactIDs: Set<Data> = []
  var bluetoothChatIDs: Set<Data> = []
  var activeConversationIDs: Set<Data> = []
  var blockedContacts: [BlockedContact] = []
  var conversationSettings = ConversationSettingsBook()
  var myName: String = ""
  var log: [String] = []

  let presenter = ChatPresenter()

  typealias InAppBanner = ChatPresenter.InAppBanner
  var onIncomingNotification: (() -> Void)? {
    get { presenter.onIncomingNotification }
    set { presenter.onIncomingNotification = newValue }
  }
  var lockedInbox = LockedInbox()
  @ObservationIgnored var pendingSharedDraft: SharedDraft?

  private(set) var isUnlocked = false

  func markUnlockedAfterRestore() {
    isUnlocked = true
  }
  /// False after any persistence failure. Processing stays frozen for the rest
  /// of the run so the live ratchet can never advance farther than sealed state.
  var isPersistenceHealthy = true
  var isIdentityMoveFrozen = false
  var didWarnAboutSaveFailure = false
  let persistence: SessionPersistence

  private(set) var coreClient: PigeonCoreClient?
  private var coreIdentityProvider: CoreIdentityProvider?

  func preloadGroupSigningKeys() {
    guard isUnlocked else { return }
    coreIdentityProvider?.preloadScopedKeys(groupIDs: groups.map(\.groupID))
  }
  @ObservationIgnored var makeCoreIdentityProvider: (IdentityManager) -> CoreIdentityProvider =
    { identity in CoreIdentityProvider(rootIdentity: identity) }
  private var coreCheckpointStore: CoreCheckpointStore?
  @ObservationIgnored private(set) lazy var groupRelay = makeGroupRelay()
  @ObservationIgnored private(set) lazy var pairwiseRelay = makePairwiseRelay()
  @ObservationIgnored private(set) lazy var groupInviteRelay = makeGroupInviteRelay()
  @ObservationIgnored var resolveGroupCoordinatorKey = GroupRelayCoordinatorKey.resolve
  @ObservationIgnored var makeSourceMoveJournal: () throws -> IdentityMoveSourceJournal = {
    try IdentityMoveSourceJournal()
  }
  /// Authenticated group projection rebuilt from the Rust checkpoint. It is
  /// never persisted separately, so it cannot drift across a crash boundary.
  var groups: [PigeonGroupState] = []
  var groupInvites: [PigeonGroupInviteState] = []
  var groupInviteJoins: [PigeonGroupInviteJoinState] = []
  var pendingGroupRegistrationIDs: Set<Data> = []
  var groupRelayCapacityLimited: Set<Data> = []
  var groupConversations: [Data: GroupConversation] = [:]
  var coreSnapshotGeneration: UInt64 = 0
  var meshedPairwiseOutboundIDs: Set<String> = []
  @ObservationIgnored var mediaStore: MediaStore?
  let attachmentTransfers = AttachmentTransfers()
  @ObservationIgnored var groupAcknowledgementFlushes: [Data: Task<Void, Never>] = [:]
  var typingIndicators: [ConversationID: TypingIndicators] = [:]
  @ObservationIgnored var typingIndicatorExpiries: [ConversationID: Task<Void, Never>] = [:]
  @ObservationIgnored var typingSignals: [ConversationID: TypingSignal] = [:]
  @ObservationIgnored var typingIdleChecks: [ConversationID: Task<Void, Never>] = [:]
  @ObservationIgnored var directReadReceipts: [Data: ReadReceiptBatch<String>] = [:]
  @ObservationIgnored var groupReadReceipts: [Data: ReadReceiptBatch<PigeonGroupReadMessage>] =
    [:]
  @ObservationIgnored var readReceiptFlushes: [ConversationID: Task<Void, Never>] = [:]

  var relayURLs: [URL] = RelaySettings.urls()

  convenience init(identity: IdentityManager) {
    self.init(identity: identity, mesh: nil)
  }

  convenience init(identity: IdentityManager, mesh: MeshService?) {
    self.init(identity: identity, mesh: mesh, persistence: SessionPersistence())
  }

  init(
    identity: IdentityManager, mesh: MeshService?, persistence: SessionPersistence
  ) {
    self.identity = identity
    self.persistence = persistence
    if let mesh {
      self.mesh = mesh
      self.relay = nil
    } else {
      let connectivityEnabled = ConnectivitySettings.isEnabled
      let relay = RelayTransport(
        mailbox: Self.mailboxOwner(identity), enabled: connectivityEnabled,
        pushStore: .standard)
      self.mesh = MeshService(
        transport: CompositeTransport([
          PeerTransport(enabled: connectivityEnabled),
          LocalWiFiTransport(enabled: connectivityEnabled),
          relay,
        ]))
      self.relay = relay
      self.mesh.setConnectivityEnabled(connectivityEnabled)
    }
    if let relay {
      relay.recipients = { [weak self] in self?.relayEligibleContactIDs ?? [] }
      relay.relaysForRecipient = { [weak self] key in
        self?.relayEligibleContact(key)?.relayURLs ?? []
      }
      relay.preferredRelayForRecipient = { [weak self] key in
        self?.relayEligibleContact(key)?.preferredRelayURL
      }
      relay.onCompatibilityChange = { [weak self] incompatible in
        self?.advertiseRelays(excluding: incompatible)
      }
      relay.onDrained = { [weak self] url in self?.relayDrained(url) ?? false }
      relay.reconfigure(
        RelaySettings.urls(), draining: RelaySettings.droppedRelays.reading(now: Date()))
    }
    self.mesh.onMessage = { [weak self] data, channel in
      self?.handleInbound(data, channel: channel) ?? .retryAfterRestart
    }
    self.mesh.onConnectivity = { [weak self] in self?.flushOnConnectivity() }
  }

  /// Signs with the ML-DSA-65 root directly, not through the core client: a
  /// cold relaunch while locked must authenticate before the vault, and so
  /// the core, can load. The root seed is `afterFirstUnlock`, like every key on
  /// the locked receive path.
  private static func mailboxOwner(_ identity: IdentityManager) -> RelayTransport.MailboxOwner? {
    let publicKey = identity.publicKey
    guard let address = try? mailboxAddress(publicKey: publicKey) else { return nil }
    return RelayTransport.MailboxOwner(address: address, publicKey: publicKey) { transcript in
      try? identity.sign(transcript)
    }
  }

  func attachStore(_ store: EncryptedStore) throws {
    let resumeMove = try makeSourceMoveJournal().requiresSourceFreeze(identity: identity)
    if resumeMove {
      isIdentityMoveFrozen = true
      mesh.setConnectivityEnabled(false)
      groupInviteRelay.disconnect()
    }
    mediaStore = store.mediaStore()
    let loaded = try loadCore(store)
    let coreClient = loaded.client
    let coreSnapshot = try coreClient.stateSnapshot()
    applyCoreSnapshot(coreSnapshot)
    restoreLoadedState(loaded.state)
    applyCoreSnapshot(coreSnapshot)
    failInterruptedUploads()
    if resumeMove { return }
    try refreshGroupInvites()
    try registerPairwiseContacts()
    guard persist() else { throw SessionPersistenceError.unreadableStore }
    pruneMedia()
    Self.clearViewingCopies()
    guard purgeExpiredIncomingRequests(now: Date()) else {
      throw SessionPersistenceError.unreadableStore
    }
    try absorbCoreEvents(coreSnapshot.pendingEvents)
    let refreshedCoreSnapshot = try coreClient.stateSnapshot()
    groupRelay.reconfigure(snapshot: refreshedCoreSnapshot)
    reconfigureGroupInviteRelay(snapshot: refreshedCoreSnapshot)
    fanOutPairwiseMesh(snapshot: refreshedCoreSnapshot)
    if relay != nil {
      pairwiseRelay.reconfigure(snapshot: refreshedCoreSnapshot)
    }
    refreshRelay()
    flushGroupAcknowledgements()
    // Envelopes buffered while locked were never acked, so the relay still
    // holds them; pull them again now that they can be acked.
    if drainLockedInbox() { relay?.resubscribeOwnRelays() }
    preloadGroupSigningKeys()
    publishSpoolConfiguration()
    drainMailboxSpool()
    announceRelayMove()
    expireStaleDeliveries(now: Date())
    reconcileDeliveryStatuses(now: Date())
  }

  func refreshRelay() {
    relay?.reconfigure(RelaySettings.urls(), draining: drainingRelayURLs)
    publishSpoolConfiguration()
  }

  func send(_ text: String, to contact: Contact) {
    send(text, replySnippet: nil, linkPreview: nil, to: contact)
  }

  func send(
    _ text: String, replySnippet: String?, linkPreview: PigeonLinkPreview?,
    to contact: Contact
  ) {
    guard canSendMessage(to: contact) else { return }
    stopTyping(in: .direct(contact.id))
    guard let contactIndex = contacts.firstIndex(where: { $0.id == contact.id }) else { return }
    if contacts[contactIndex].requestState == .outgoing {
      contacts[contactIndex].introductionSent = true
    }
    var message = ChatMessage(mine: true, text: text, pending: true)
    message.replySnippet = replySnippet
    message.linkPreview = linkPreview
    message.transport = outboundChannel(for: contact)
    guard record(message, for: contact.id) else { return }
    armDeliveryDeadline(messageID: message.id, contactID: contact.id)
    if canUseCorePairwise(with: contact) {
      transmit(message, to: contact)
    } else {
      note(.messageQueued)
      note(.coreUnavailable)
    }
  }

  func transmit(_ message: ChatMessage, to contact: Contact) {
    guard canUseCorePairwise(with: contact),
      transmitDirectCore(message, to: contact)
    else { return }
    let channel = outboundChannel(for: contact)
    if message.transport != channel {
      setTransport(channel, messageID: message.id, contactID: contact.id)
    }
    if conversationStore.delivery(messageID: message.id, contactID: contact.id) != .delivered {
      setDelivery(.sent, messageID: message.id, contactID: contact.id)
      persist()
    }
  }

}

extension SessionManager {
  private func loadCore(_ store: EncryptedStore) throws -> (
    state: SessionPersistence.Loaded, client: PigeonCoreClient
  ) {
    let loaded = try persistence.attach(store)
    let coreIdentityProvider = makeCoreIdentityProvider(identity)
    let coreCheckpointStore = CoreCheckpointStore(appStore: store)
    let existingCheckpoint = try coreCheckpointStore.load()
    if store.isDefaultStore, CoreCheckpointStore.hasCheckpointEvidence,
      existingCheckpoint == nil
    {
      throw PlatformError.Corrupt
    }
    if store.isDefaultStore, existingCheckpoint != nil {
      CoreCheckpointStore.markCheckpointCreated()
    }
    let coreClient = try PigeonCoreClient(
      identity: coreIdentityProvider, store: coreCheckpointStore)
    if existingCheckpoint == nil {
      // The first unlock writes the core checkpoint, so a store that cannot
      // persist fails here, before the session unlocks, and an identity move
      // always has a checkpoint to carry.
      _ = try coreClient.execute(
        PigeonCoreCommand(
          id: "create-checkpoint-v1", body: .acknowledgeEffects(PigeonAcknowledgeEffects())))
    }
    self.coreIdentityProvider = coreIdentityProvider
    self.coreCheckpointStore = coreCheckpointStore
    self.coreClient = coreClient
    return (loaded, coreClient)
  }

  func prepareIdentityMoveArchive(transferID: UUID) throws -> IdentityMoveArchive {
    guard isUnlocked, isPersistenceHealthy, !isIdentityMoveFrozen,
      let coreCheckpointStore, let checkpoint = try coreCheckpointStore.load()
    else { throw PlatformError.Unavailable }
    isIdentityMoveFrozen = true
    mesh.setConnectivityEnabled(false)
    groupRelay.disconnect()
    groupInviteRelay.disconnect()
    pairwiseRelay.disconnect()
    do {
      guard persist() else { throw SessionPersistenceError.unreadableStore }
      let persisted = PersistedCoreCheckpoint(
        generation: checkpoint.generation, bytes: checkpoint.bytes,
        sha256: checkpoint.sha256)
      return try IdentityMoveArchive(
        transferID: transferID,
        rootSeed: identity.rootSeed,
        scopedKeySeeds: CoreIdentityProvider.exportStoredScopedKeys(),
        checkpoint: persisted,
        appState: persistence.exportIdentityMoveState(),
        relayURLs: RelaySettings.urls().map(\.absoluteString),
        disabledRelayURLs: RelaySettings.entries().filter { !$0.enabled }
          .map(\.url.absoluteString),
        droppedRelays: RelaySettings.droppedRelays)
    } catch {
      cancelIdentityMove()
      throw error
    }
  }

  func cancelIdentityMove() {
    guard isIdentityMoveFrozen else { return }
    isIdentityMoveFrozen = false
    mesh.setConnectivityEnabled(ConnectivitySettings.isEnabled)
    if let snapshot = try? coreClient?.stateSnapshot() {
      groupRelay.reconfigure(snapshot: snapshot)
      reconfigureGroupInviteRelay(snapshot: snapshot)
      pairwiseRelay.reconfigure(snapshot: snapshot)
    }
  }

}

extension SessionManager {

  func isEphemeral(_ contact: Contact) -> Bool { ephemeralContactIDs.contains(contact.id) }

  func setEphemeral(_ on: Bool, for contact: Contact) {
    guard let current = contacts.first(where: { $0.id == contact.id }),
      current.requestState == .none
    else { return }
    applyEphemeral(on, for: contact.id, announce: true)
    sendEphemeralState(to: contact)
  }

  func applyEphemeral(_ on: Bool, for contactID: Data, announce: Bool) {
    let changed = ephemeralContactIDs.contains(contactID) != on
    if on { ephemeralContactIDs.insert(contactID) } else { ephemeralContactIDs.remove(contactID) }
    if changed && announce {
      record(
        ChatMessage(
          mine: false, text: on ? "Ephemeral enabled" : "Ephemeral disabled", system: true),
        for: contactID)
    }
    persist()
  }

  func sendEphemeralState(to contact: Contact) {
    guard let current = contacts.first(where: { $0.id == contact.id }),
      current.requestState == .none,
      canUseCorePairwise(with: current)
    else { return }
    _ = try? sendDirectCoreApplication(
      .ephemeralState(enabled: ephemeralContactIDs.contains(current.id)), id: UUID(), to: current)
  }
}
