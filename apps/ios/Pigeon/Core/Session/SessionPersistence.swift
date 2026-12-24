import CryptoKit
import Foundation
import PigeonClientSDK
import PigeonFFI

enum SessionPersistenceError: Error {
  case unreadableStore
  case loadFailed(any Error)
  /// The client's history did not give back every message it was handed.
  case incompleteMove
}

@MainActor
final class SessionPersistence {

  private var store: EncryptedStore?
  /// Durable intent for a full save. It exists only while a commit still needs
  /// to be applied or cleaned up.
  private var transactionStore: EncryptedStore?

  /// The Olm state of an install from before post-quantum Pigeon.
  private static let retiredCryptoSuffix = ".crypto"
  private static let transactionSuffix = ".transaction"

  struct Loaded {
    var contacts: [Contact]
    var conversations: [Data: [ChatMessage]]
    var groupConversations: [Data: GroupConversation]
    var ephemeralContactIDs: Set<Data>
    var localChatIDs: Set<Data>
    var activeConversationIDs: Set<Data>
    var blockedContacts: [BlockedContact]
    var myName: String
    /// Nil for a store written before chats had settings.
    var conversationSettings: ConversationSettingsBook?
    var ownDevices: [OwnDevice] = []
    /// Contacts stored before post-quantum Pigeon. They have no member id, so
    /// they cannot be carried forward; the person must share their card again.
    var droppedLegacyContactCount: Int
    /// The messages are in the client's history, not in `conversations`.
    var messagesMoved = false
  }

  struct Snapshot: Equatable {
    var contacts: [Contact]
    var conversations: [Data: [ChatMessage]]
    var groupConversations: [Data: GroupConversation] = [:]
    var ephemeralContactIDs: Set<Data>
    var localChatIDs: Set<Data> = []
    var activeConversationIDs: Set<Data> = []
    var blockedContacts: [BlockedContact] = []
    var myName: String
    var conversationSettings = ConversationSettingsBook()
    var ownDevices: [OwnDevice] = []
    /// The messages are in the client's history, and this has none.
    var messagesMoved = false
  }

  /// Whether the store on disk leaves the messages to the client's history. It
  /// never goes back.
  private(set) var messagesMoved = false
  /// Chats of contacts from before post-quantum Pigeon. Nothing shows them.
  private(set) var strays: [String: [ChatMessage]] = [:]
  /// What the user cleared from groups in an app up to 2.6.
  private(set) var clearedGroupMessages: [HistoryMessageRef] = []
  private var saved: Snapshot?

  func attach(_ store: EncryptedStore) throws -> Loaded {
    let transactionStore = store.companion(suffix: Self.transactionSuffix)
    let bulk: PersistedState
    do {
      if let pending = try transactionStore.load(PersistedStateTransaction.self) {
        guard store.save(pending.bulk), transactionStore.wipe() else {
          throw SessionPersistenceError.unreadableStore
        }
      }
      bulk = try store.load(PersistedState.self) ?? PersistedState()
    } catch {
      throw SessionPersistenceError.loadFailed(error)
    }
    let contacts = try Self.decodeContacts(bulk.contacts)
    let groups = try Self.decodeGroupConversations(bulk.groupConversations)
    var conversations = try Self.decodeConversations(bulk.conversations)
    strays = [:]
    for id in conversations.keys where id.count != HistoryMessageRef.memberIDBytes {
      strays[id.base64EncodedString()] = conversations.removeValue(forKey: id)
    }
    let loaded = try Loaded(
      contacts: contacts,
      conversations: conversations,
      groupConversations: groups.mapValues(\.group),
      ephemeralContactIDs: Self.decodeIDs(bulk.ephemeralContactIDs),
      localChatIDs: Self.decodeIDs(bulk.bluetoothContactIDs),
      activeConversationIDs: Self.decodeIDs(bulk.activeConversationIDs),
      blockedContacts: bulk.blockedContacts.map(BlockedContact.init),
      myName: bulk.myName,
      conversationSettings: try bulk.conversationSettings.map(Self.decodeConversationSettings),
      ownDevices: bulk.ownDevices,
      droppedLegacyContactCount: bulk.contacts.count - contacts.count,
      messagesMoved: bulk.messagesMoved)
    clearedGroupMessages = Self.cleared(from: groups)
    messagesMoved = bulk.messagesMoved
    saved = nil
    store.companion(suffix: Self.retiredCryptoSuffix).wipe()
    self.store = store
    self.transactionStore = transactionStore
    return loaded
  }

  private static func cleared(from groups: [Data: PersistedGroup]) -> [HistoryMessageRef] {
    groups.flatMap { id, persisted in
      persisted.cleared.compactMap { entry in
        guard case .deleted = entry.content else { return nil }
        return entry.sender.map { HistoryMessageRef.group(id, entry.id, from: $0) }
      }
    }
  }

  func exportIdentityMoveState() throws -> PersistedState {
    guard let store, transactionIsClear(),
      let state = try store.load(PersistedState.self)
    else { throw SessionPersistenceError.unreadableStore }
    return state
  }

  private static func encodeContact(_ contact: Contact) -> PersistedContact {
    PersistedContact(
      name: contact.displayName, memberID: contact.id, contactCard: contact.card?.encoded,
      relayURLs: contact.relayURLs.map(\.absoluteString),
      preferredRelayURL: contact.preferredRelayURL?.absoluteString,
      verifiedInPerson: contact.verifiedInPerson,
      requestState: contact.requestState,
      introductionSent: contact.introductionSent ? 1 : 0,
      introductionReceived: contact.introductionReceived ? 1 : 0,
      requestCreatedAt: contact.requestCreatedAt?.timeIntervalSince1970,
      cardIssuedAt: contact.cardIssuedAt, linkedDevices: contact.linkedDevices)
  }

  /// A contact stored before post-quantum Pigeon has no member id or card and
  /// is left out; `Loaded.droppedLegacyContactCount` reports it. A card that no
  /// longer decodes means the store is damaged, so the load fails.
  private static func decodeContacts(_ persisted: [PersistedContact]) throws -> [Contact] {
    try persisted.compactMap { persisted in
      let card = try persisted.contactCard.map { encoded in
        guard let card = try? PigeonContactCard(decoding: encoded) else {
          throw SessionPersistenceError.unreadableStore
        }
        return card
      }
      guard let id = persisted.memberID ?? card?.memberID else { return nil }
      return Contact(
        id: id, linkedDevices: persisted.linkedDevices, card: card,
        displayName: persisted.name,
        relayURLs: persisted.relayURLs.compactMap { URL(string: $0) },
        preferredRelayURL: persisted.preferredRelayURL.flatMap { URL(string: $0) },
        verifiedInPerson: persisted.verifiedInPerson,
        requestState: persisted.requestState ?? .none,
        introductionSent: persisted.introductionSent == 1,
        introductionReceived: persisted.introductionReceived == 1,
        requestCreatedAt: persisted.requestCreatedAt.map(Date.init(timeIntervalSince1970:)),
        cardIssuedAt: persisted.cardIssuedAt ?? 0)
    }
  }

  private static func decodeConversations(_ stored: [String: [ChatMessage]]) throws -> [Data:
    [ChatMessage]]
  {
    var loaded: [Data: [ChatMessage]] = [:]
    for (key, messages) in stored {
      guard let id = Data(base64Encoded: key) else {
        throw SessionPersistenceError.unreadableStore
      }
      loaded[id] = messages
    }
    return loaded
  }

  private static func decodeGroupConversations(
    _ stored: [String: PersistedGroup]
  ) throws -> [Data: PersistedGroup] {
    var loaded: [Data: PersistedGroup] = [:]
    for (key, conversation) in stored {
      guard let id = Data(base64Encoded: key), id == conversation.group.id else {
        throw SessionPersistenceError.unreadableStore
      }
      loaded[id] = conversation
    }
    return loaded
  }

  private static func decodeConversationSettings(
    _ stored: PersistedConversationSettings
  ) throws -> ConversationSettingsBook {
    var entries: [ConversationID: ConversationSettings] = [:]
    for (key, settings) in stored.entries {
      guard let id = ConversationID(storageKey: key) else {
        throw SessionPersistenceError.unreadableStore
      }
      entries[id] = settings
    }
    return ConversationSettingsBook(entries: entries)
  }

  private static func decodeIDs(_ stored: [String]) throws -> Set<Data> {
    var ids: Set<Data> = []
    for encoded in stored {
      guard let id = Data(base64Encoded: encoded) else {
        throw SessionPersistenceError.unreadableStore
      }
      ids.insert(id)
    }
    return ids
  }
}

extension SessionPersistence {
  static func wipeDefaultStoreFamily() -> Bool {
    let store = EncryptedStore(key: SymmetricKey(size: .bits256))
    let transactionStore = store.companion(suffix: Self.transactionSuffix)
    let coreStore = store.companion(suffix: CoreCheckpointStore.companionSuffix)
    return wipe(
      store: store,
      transactionStore: transactionStore,
      coreStore: coreStore)
  }

  /// Whether a store is attached, so a save can land.
  var isAttached: Bool { store != nil }

  @discardableResult
  func wipeAll() -> Bool {
    guard let store, let transactionStore else { return false }
    let wiped = Self.wipe(
      store: store,
      transactionStore: transactionStore,
      coreStore: store.companion(suffix: CoreCheckpointStore.companionSuffix))
    if wiped {
      saved = nil
      self.store = nil
      self.transactionStore = nil
    }
    return wiped
  }

  private static func wipe(
    store: EncryptedStore,
    transactionStore: EncryptedStore,
    coreStore: EncryptedStore
  ) -> Bool {
    let bulkWiped = store.wipe()
    let cryptoWiped = store.companion(suffix: retiredCryptoSuffix).wipe()
    let transactionWiped = transactionStore.wipe()
    let coreWiped = coreStore.wipe()
    let mediaWiped = store.mediaStore()?.wipe() ?? false
    let movedWiped = store.companion(suffix: MovedEngineState.companionSuffix).wipe()
    let cloudWiped = store.companion(suffix: CloudHistory.settingsSuffix).wipe()
    let engineWiped = wipeEngine(store.engineDirectory)
    return bulkWiped && cryptoWiped && transactionWiped && coreWiped && mediaWiped && movedWiped
      && cloudWiped && engineWiped
  }

  static func wipeEngine(_ directory: URL?) -> Bool {
    guard let directory else { return false }
    guard FileManager.default.fileExists(atPath: directory.path) else { return true }
    do {
      try eraseMessagingStorage(storageDir: directory.path)
      try FileManager.default.removeItem(at: directory)
      return true
    } catch {
      return false
    }
  }

  /// Writes one recoverable full generation. The journal becomes durable before
  /// the store changes and is removed only after the store lands.
  @discardableResult
  func save(_ snapshot: Snapshot) -> Bool {
    guard snapshot != saved else { return true }
    guard let store, let transactionStore, transactionIsClear(),
      snapshot.messagesMoved || !messagesMoved
    else { return false }
    saved = nil
    guard let bulk = bulk(of: snapshot) else { return false }
    guard transactionStore.save(PersistedStateTransaction(bulk: bulk)) else {
      return false
    }
    guard store.save(bulk) else { return false }
    messagesMoved = snapshot.messagesMoved
    guard transactionStore.wipe() else { return false }
    saved = snapshot
    return true
  }

  private func bulk(of snapshot: Snapshot) -> PersistedState? {
    var conversationsByKey = strays
    for (id, messages) in snapshot.conversations {
      conversationsByKey[id.base64EncodedString()] = messages
    }
    var groupConversationsByKey: [String: PersistedGroup] = [:]
    for (id, conversation) in snapshot.groupConversations {
      guard id == conversation.id else { return nil }
      groupConversationsByKey[id.base64EncodedString()] = PersistedGroup(conversation)
    }
    var bulk = PersistedState(
      contacts: snapshot.contacts.map(Self.encodeContact),
      conversations: conversationsByKey,
      groupConversations: groupConversationsByKey,
      ephemeralContactIDs: snapshot.ephemeralContactIDs.map { $0.base64EncodedString() },
      bluetoothContactIDs: snapshot.localChatIDs.map { $0.base64EncodedString() },
      activeConversationIDs: snapshot.activeConversationIDs.map { $0.base64EncodedString() },
      blockedContacts: snapshot.blockedContacts.map(PersistedBlockedContact.init),
      myName: snapshot.myName,
      conversationSettings: PersistedConversationSettings(entries: Dictionary(
        uniqueKeysWithValues: snapshot.conversationSettings.entries.map { id, settings in
          (id.storageKey, settings)
        })))
    bulk.messagesMoved = snapshot.messagesMoved
    bulk.ownDevices = snapshot.ownDevices
    return bulk
  }

  /// Whether no save was cut short. The next `attach` finishes one that was.
  func transactionIsClear() -> Bool {
    guard let transactionStore else { return false }
    do {
      return try transactionStore.load(PersistedStateTransaction.self) == nil
    } catch {
      return false
    }
  }

}

private extension BlockedContact {
  init(_ persisted: PersistedBlockedContact) {
    self.init(id: persisted.id, displayName: persisted.name, devices: persisted.devices)
  }
}

private extension PersistedBlockedContact {
  init(_ blocked: BlockedContact) {
    self.init(id: blocked.id, name: blocked.displayName, devices: blocked.devices)
  }
}
