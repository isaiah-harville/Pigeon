import Foundation
import PigeonClientSDK

@MainActor
@Observable
final class SessionManager {

  let identity: IdentityManager
  /// Runs every chat: keys, delivery, and relays. Nil until the first unlock,
  /// and while a phone-to-phone move holds this phone's identity.
  var engine: (any MessagingClientProtocol)?
  @ObservationIgnored var connections: EngineConnections?
  @ObservationIgnored var engineUpdates: Task<Void, Never>?
  @ObservationIgnored var background: (any BackgroundReceiving)?
  @ObservationIgnored var clock: () -> Date = { Date() }
  @ObservationIgnored var sendingTime = SendingTime(begin: SendingTime.fromSystem)
  /// Opens the engine for an unlocked store. Tests hand over a fake.
  @ObservationIgnored var openEngine:
    @MainActor (SessionManager, EncryptedStore) async throws -> any MessagingClientProtocol
  /// The first unlock after updating from a version before 2.6 is moving its
  /// state into the engine.
  var isMovingToEngine = false

  var contacts: [Contact] = []
  let conversationStore = ConversationStore()
  var ephemeralContactIDs: Set<Data> = []
  /// Chats an earlier version kept off relays. See `EngineHandover`.
  var localChatIDs: Set<Data> = []
  var activeConversationIDs: Set<Data> = []
  var blockedContacts: [BlockedContact] = []
  var ownDevices: [OwnDevice] = []
  /// Whether this app offers to link devices.
  @ObservationIgnored var linksDevices = DeviceLinking.isOn
  @ObservationIgnored weak var linkFlow: LinkFlow?
  var oldMessages = OldMessages()
  @ObservationIgnored var hasUnshownOldMessages = false
  @ObservationIgnored var oldMessagesReader: Task<Void, Never>?
  var conversationSettings = ConversationSettingsBook()
  var myName: String = ""
  var log: [String] = []

  let presenter = ChatPresenter()

  typealias InAppBanner = ChatPresenter.InAppBanner
  var onIncomingNotification: (() -> Void)? {
    get { presenter.onIncomingNotification }
    set { presenter.onIncomingNotification = newValue }
  }
  /// The unlock prompt fires once per locked session.
  @ObservationIgnored var announcedWhileLocked = false
  @ObservationIgnored var pendingSharedDraft: SharedDraft?

  var isUnlocked = false
  /// False after any persistence failure. Messaging stays stopped for the rest
  /// of the run, and the engine keeps every event history could not record.
  var isPersistenceHealthy = true
  var isIdentityMoveFrozen = false
  var didWarnAboutSaveFailure = false
  let persistence: SessionPersistence
  /// Where messages are kept. Nil until the first unlock, and on a phone whose
  /// identity moved away before its messages came to the client's history.
  @ObservationIgnored var history: ChatHistory?
  /// Group messages and reactions of this phone that history does not have yet.
  @ObservationIgnored var echoes: [Data: Set<String>] = [:]
  @ObservationIgnored var attachedStore: EncryptedStore?
  /// Nil in a build that cannot use iCloud.
  @ObservationIgnored var cloudHistory = HistoryCloud.ofThisBuild.map { cloud in
    CloudHistory(cloud, quiet: .seconds(5))
  }

  var restoredNames = RestoredNames()

  @ObservationIgnored var coreIdentityProvider: CoreIdentityProvider?
  @ObservationIgnored var makeCoreIdentityProvider: (IdentityManager) -> CoreIdentityProvider =
    { identity in CoreIdentityProvider(rootIdentity: identity) }
  @ObservationIgnored var makeSourceMoveJournal: () throws -> IdentityMoveSourceJournal = {
    try IdentityMoveSourceJournal()
  }
  /// The engine's groups. They are never saved with history, so the two
  /// cannot drift apart across a crash.
  var groups: [ChatGroup] = []
  @ObservationIgnored var cachedMemberID: (rootKey: Data, id: Data)?
  var groupInvites: [Invite] = []
  var groupInviteJoins: [InviteJoin] = []
  var pendingGroupRegistrationIDs: Set<Data> = []
  var groupRelayCapacityLimited: Set<Data> = []
  var groupConversations: [Data: GroupConversation] = [:]
  @ObservationIgnored var mediaStore: MediaStore?
  let attachmentTransfers = AttachmentTransfers()
  var typingIndicators: [ConversationID: TypingIndicators] = [:]
  @ObservationIgnored var typingIndicatorExpiries: [ConversationID: Task<Void, Never>] = [:]
  @ObservationIgnored var typingSignals: [ConversationID: TypingSignal] = [:]
  @ObservationIgnored var typingIdleChecks: [ConversationID: Task<Void, Never>] = [:]
  @ObservationIgnored var directReadReceipts: [Data: ReadReceiptBatch<String>] = [:]
  @ObservationIgnored var groupReadReceipts: [Data: ReadReceiptBatch<DisplayedGroupMessage>] = [:]
  @ObservationIgnored var readReceiptFlushes: [ConversationID: Task<Void, Never>] = [:]

  /// The user's relays that carry their mail, which contacts are told about.
  var relayURLs: [URL] = RelaySettings.urls()
  /// Relays this version cannot talk to. They are left out until they answer.
  var incompatibleRelayURLs: Set<URL> = RelaySettings.incompatible {
    didSet { RelaySettings.incompatible = incompatibleRelayURLs }
  }
  var relayStatuses: [RelayStatus] = []
  /// The newest APNs answer: a token, or nil inside for pushes turned off.
  @ObservationIgnored var pushToken: String??

  convenience init(identity: IdentityManager) {
    self.init(identity: identity, background: EngineBackground.shared) { session, store in
      let provider = session.makeCoreIdentityProvider(session.identity)
      session.coreIdentityProvider = provider
      return try await EngineLauncher(
        session: session, store: store, identity: provider
      ).open()
    }
  }

  init(
    identity: IdentityManager, background: (any BackgroundReceiving)?,
    openEngine:
      @escaping @MainActor (SessionManager, EncryptedStore) async throws
      -> any MessagingClientProtocol
  ) {
    self.identity = identity
    self.persistence = SessionPersistence()
    self.background = background
    self.openEngine = openEngine
  }

  func send(_ text: String, to contact: Contact) {
    send(text, answering: nil, linkPreview: nil, to: contact)
  }

  func send(
    _ text: String, answering: ChatMessage?, linkPreview: MessageLinkPreview?,
    to contact: Contact
  ) {
    guard canSendMessage(to: contact), !MessageText.isTooLong(text) else { return }
    stopTyping(in: .direct(contact.id))
    guard let contactIndex = contactIndex(contact.id) else { return }
    if contacts[contactIndex].requestState == .outgoing {
      contacts[contactIndex].introductionSent = true
    }
    var message = ChatMessage(mine: true, text: text, pending: true)
    message.replySnippet = answering.flatMap { quote(of: $0, to: contact) }
    message.linkPreview = linkPreview
    message.transport = outboundChannel(for: contact)
    guard record(message, for: contact.id) else { return }
    armDeliveryDeadline(messageID: message.id, contactID: contact.id)
    transmit(message, to: contact)
  }
}

extension SessionManager {

  func isEphemeral(_ contact: Contact) -> Bool { ephemeralContactIDs.contains(contact.id) }

  func setEphemeral(_ on: Bool, for contact: Contact) {
    guard let current = knownContact(contact.id),
      current.requestState == .none
    else { return }
    applyEphemeral(on, for: current.id, announce: true)
    sendEphemeralState(to: current)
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

  /// What a reply to `message` repeats. Nil for one from an ephemeral time that
  /// has ended, because both sides would then keep the quote.
  func quote(of message: ChatMessage, to contact: Contact) -> String? {
    staysOutOfHistory(message, with: contact) ? nil : message.replySnippetText
  }

  /// Whether `message` was said in an ephemeral chat that has ended since.
  func staysOutOfHistory(_ message: ChatMessage, with contact: Contact) -> Bool {
    !isEphemeral(contact)
      && !conversationStore.isSaved(messageID: message.id, contactID: contact.id)
  }

  private func sendEphemeralState(to contact: Contact) {
    command { engine in
      _ = try engine.setEphemeral(
        memberId: contact.id.hexEncoded, enabled: ephemeralContactIDs.contains(contact.id))
    }
  }
}
