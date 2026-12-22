import Foundation
import PigeonClientSDK
import PigeonFFI

@MainActor
@Observable
final class SessionManager {

  let identity: IdentityManager
  /// Reads this device's mailboxes. Nil in tests that open no network.
  let relay: RelayTransport?
  /// Sends 1:1 items to contacts' mailboxes.
  let pairwiseRelay: (any PairwiseDepositing)?

  var contacts: [Contact] = []
  let conversationStore = ConversationStore()
  var ephemeralContactIDs: Set<Data> = []
  /// Chats an earlier version kept off relays. See `moveLocalChatsToRelays`.
  var localChatIDs: Set<Data> = []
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

  /// Returns to the unlock screen, so a restore that fails part way is shown
  /// there and can be tried again.
  private func lockAfterFailedRestore() {
    isUnlocked = false
    disconnectRelays()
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
  private(set) var coreCheckpointStore: CoreCheckpointStore?
  @ObservationIgnored private(set) lazy var groupRelay = makeGroupRelay()
  @ObservationIgnored private(set) lazy var groupInviteRelay = makeGroupInviteRelay()
  @ObservationIgnored var resolveGroupCoordinatorKey = GroupRelayCoordinatorKey.resolve
  @ObservationIgnored var makeSourceMoveJournal: () throws -> IdentityMoveSourceJournal = {
    try IdentityMoveSourceJournal()
  }
  /// Authenticated group projection rebuilt from the Rust checkpoint. It is
  /// never persisted separately, so it cannot drift across a crash boundary.
  var groups: [ChatGroup] = []
  /// The same groups as the core names them, for its commands.
  @ObservationIgnored var coreGroups: [PigeonGroupState] = []
  @ObservationIgnored var cachedMemberID: (rootKey: Data, id: Data)?
  var groupInvites: [PigeonGroupInviteState] = []
  var groupInviteJoins: [PigeonGroupInviteJoinState] = []
  var pendingGroupRegistrationIDs: Set<Data> = []
  var groupRelayCapacityLimited: Set<Data> = []
  var groupConversations: [Data: GroupConversation] = [:]
  var coreSnapshotGeneration: UInt64 = 0
  @ObservationIgnored var mediaStore: MediaStore?
  @ObservationIgnored var mailboxSpool: MailboxSpool? = .shared
  let attachmentTransfers = AttachmentTransfers()
  @ObservationIgnored var groupAcknowledgementFlushes: [Data: Task<Void, Never>] = [:]
  var typingIndicators: [ConversationID: TypingIndicators] = [:]
  @ObservationIgnored var typingIndicatorExpiries: [ConversationID: Task<Void, Never>] = [:]
  @ObservationIgnored var typingSignals: [ConversationID: TypingSignal] = [:]
  @ObservationIgnored var typingIdleChecks: [ConversationID: Task<Void, Never>] = [:]
  @ObservationIgnored var directReadReceipts: [Data: ReadReceiptBatch<String>] = [:]
  @ObservationIgnored var groupReadReceipts: [Data: ReadReceiptBatch<DisplayedGroupMessage>] = [:]
  @ObservationIgnored var readReceiptFlushes: [ConversationID: Task<Void, Never>] = [:]

  var relayURLs: [URL] = RelaySettings.urls()

  convenience init(identity: IdentityManager) {
    self.init(
      identity: identity,
      relay: RelayTransport(
        mailbox: Self.mailboxOwner(identity), enabled: ConnectivitySettings.isEnabled,
        pushStore: .standard),
      pairwiseRelay: PairwiseRelayTransport())
  }

  init(
    identity: IdentityManager, relay: RelayTransport?,
    pairwiseRelay: (any PairwiseDepositing)?
  ) {
    self.identity = identity
    self.persistence = SessionPersistence()
    self.relay = relay
    self.pairwiseRelay = pairwiseRelay
    if let relay {
      relay.onCompatibilityChange = { [weak self] incompatible in
        self?.advertiseRelays(excluding: incompatible)
      }
      relay.acceptsSignals = { [weak self] in self?.isUnlocked ?? false }
      relay.onDrained = { [weak self] url in self?.relayDrained(url) ?? false }
      relay.onMessage = { [weak self] packet in self?.receive(packet) ?? .retryAfterRestart }
      relay.onConnectivity = { [weak self] in self?.flushOnConnectivity() }
      relay.reconfigure(
        RelaySettings.urls(), draining: RelaySettings.droppedRelays.reading(now: Date()))
    }
    pairwiseRelay?.onEffectDelivered = { [weak self] itemID in
      self?.acknowledgeCoreOutbound(itemID) ?? false
    }
    pairwiseRelay?.cardRelays = { [weak self] memberID in
      self?.contacts.first { $0.id == memberID }?.relayURLs ?? []
    }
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
    if resumeMove { freezeForIdentityMove() }
    mediaStore = store.mediaStore()
    let loaded = try loadCore(store)
    let coreClient = loaded.client
    let coreSnapshot = try coreClient.stateSnapshot()
    applyCoreSnapshot(coreSnapshot)
    restoreLoadedState(loaded.state)
    applyCoreSnapshot(coreSnapshot)
    failInterruptedUploads()
    if resumeMove { return }
    do {
      try resumeSession(coreClient)
    } catch {
      lockAfterFailedRestore()
      throw error
    }
  }

  /// The first command here absorbs the events an earlier run left behind.
  private func resumeSession(_ coreClient: PigeonCoreClient) throws {
    try refreshGroupInvites()
    try registerPairwiseContacts()
    moveLocalChatsToRelays()
    guard persist() else { throw SessionPersistenceError.unreadableStore }
    pruneMedia()
    Self.clearViewingCopies()
    guard purgeExpiredIncomingRequests(now: Date()) else {
      throw SessionPersistenceError.unreadableStore
    }
    let snapshot = try coreClient.stateSnapshot()
    reconfigureRelays(snapshot: snapshot)
    refreshRelay()
    flushGroupAcknowledgements()
    // Envelopes buffered while locked were never acked, so the relay still
    // holds them; pull them again now that they can be acked.
    if drainLockedInbox() { relay?.resubscribeOwnRelays() }
    preloadGroupSigningKeys()
    resumeSpool()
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
    _ text: String, replySnippet: String?, linkPreview: MessageLinkPreview?,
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
}

extension SessionManager {
  func transmit(_ message: ChatMessage, to contact: Contact) {
    transmit(message, to: contact, commandID: Self.sendCommandID(message.id))
  }

  func transmit(_ message: ChatMessage, to contact: Contact, commandID: String) {
    guard canUseCorePairwise(with: contact),
      transmitDirectCore(message, to: contact, commandID: commandID)
    else { return }
    let channel = outboundChannel(for: contact)
    if message.transport != channel {
      setTransport(channel, messageID: message.id, contactID: contact.id)
    }
  }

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
