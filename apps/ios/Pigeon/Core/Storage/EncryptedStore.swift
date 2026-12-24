import CryptoKit
import Foundation
import PigeonClientSDK

nonisolated enum EncryptedStoreError: Error {
  case locationUnavailable
  case unreadable(any Error)
  case notErased
  case authenticationFailed
  case invalidPayload(any Error)
}

struct PersistedContact: Codable {
  var name: String
  /// Nil in a store written before 2.6, where the card names the contact.
  var memberID: Data?
  /// The contact's encoded version 4 card. A contact with neither this nor a
  /// member id was stored before post-quantum Pigeon and cannot be carried
  /// forward.
  var contactCard: Data?
  var relayURLs: [String]
  var preferredRelayURL: String?
  var verifiedInPerson: Bool
  var requestState: ContactRequestState?
  var introductionSent: Int?
  var introductionReceived: Int?
  var requestCreatedAt: TimeInterval?
  var cardIssuedAt: UInt64?
  /// Set for a contact who linked several devices.
  var linkedDevices: [Data] = []
}

extension PersistedContact {
  private enum CodingKeys: String, CodingKey {
    case name, memberID, contactCard, relayURLs, preferredRelayURL
    case verifiedInPerson, requestState, introductionSent, introductionReceived, requestCreatedAt
    case cardIssuedAt, linkedDevices
  }

  /// Stores written before in-person verification was recorded lack
  /// `verifiedInPerson`; those contacts read as unverified so trust fails closed.
  /// Stores written before post-quantum Pigeon lack `contactCard`.
  init(from decoder: Decoder) throws {
    let values = try decoder.container(keyedBy: CodingKeys.self)
    name = try values.decode(String.self, forKey: .name)
    memberID = try values.decodeIfPresent(Data.self, forKey: .memberID)
    contactCard = try values.decodeIfPresent(Data.self, forKey: .contactCard)
    relayURLs = try values.decodeIfPresent([String].self, forKey: .relayURLs) ?? []
    preferredRelayURL = try values.decodeIfPresent(String.self, forKey: .preferredRelayURL)
    verifiedInPerson =
      try values.decodeIfPresent(Bool.self, forKey: .verifiedInPerson) ?? false
    requestState = try values.decodeIfPresent(ContactRequestState.self, forKey: .requestState)
    introductionSent = try values.decodeIfPresent(Int.self, forKey: .introductionSent)
    introductionReceived = try values.decodeIfPresent(Int.self, forKey: .introductionReceived)
    requestCreatedAt = try values.decodeIfPresent(TimeInterval.self, forKey: .requestCreatedAt)
    cardIssuedAt = try values.decodeIfPresent(UInt64.self, forKey: .cardIssuedAt)
    linkedDevices = try values.decodeIfPresent([Data].self, forKey: .linkedDevices) ?? []
  }
}

struct PersistedBlockedContact: Codable {
  var id: Data
  var name: String
  var devices: [Data] = []
}

extension PersistedBlockedContact {
  private enum CodingKeys: String, CodingKey { case id, name, devices }

  init(from decoder: Decoder) throws {
    let values = try decoder.container(keyedBy: CodingKeys.self)
    id = try values.decode(Data.self, forKey: .id)
    name = try values.decode(String.self, forKey: .name)
    devices = try values.decodeIfPresent([Data].self, forKey: .devices) ?? []
  }
}

struct PersistedState: Codable {
  var contacts: [PersistedContact] = []
  var conversations: [String: [ChatMessage]] = [:]
  var groupConversations: [String: PersistedGroup] = [:]
  /// Messages are in the client's history, and `conversations` holds only
  /// chats that have no contact to stand under.
  var messagesMoved = false
  var ephemeralContactIDs: [String] = []
  /// Chats a version up to 2.4 kept off relays, until they are moved to them.
  var bluetoothContactIDs: [String] = []
  var activeConversationIDs: [String] = []
  var blockedContacts: [PersistedBlockedContact] = []
  var myName: String = ""
  /// Nil in a store written before chats had settings.
  var conversationSettings: PersistedConversationSettings?
  /// Empty until the user links a device.
  var ownDevices: [OwnDevice] = []
}

/// Each chat's settings, keyed by `ConversationID.storageKey`.
struct PersistedConversationSettings: Codable {
  var entries: [String: ConversationSettings]
}

extension PersistedState {
  private enum CodingKeys: String, CodingKey {
    case contacts, conversations, groupConversations, ephemeralContactIDs, bluetoothContactIDs
    case activeConversationIDs, blockedContacts, myName, conversationSettings
    case strayConversations, ownDevices
  }

  /// Stands where versions up to 2.6 expect the messages, so that they refuse
  /// the store instead of showing empty chats.
  private static let movedMarker = "in the client's history"

  init(from decoder: Decoder) throws {
    let values = try decoder.container(keyedBy: CodingKeys.self)
    contacts = try values.decodeIfPresent([PersistedContact].self, forKey: .contacts) ?? []
    messagesMoved =
      (try? values.decode(String.self, forKey: .conversations)) == Self.movedMarker
    conversations =
      try values.decodeIfPresent(
        [String: [ChatMessage]].self,
        forKey: messagesMoved ? .strayConversations : .conversations) ?? [:]
    groupConversations =
      try values.decodeIfPresent([String: PersistedGroup].self, forKey: .groupConversations)
      ?? [:]
    ephemeralContactIDs =
      try values.decodeIfPresent([String].self, forKey: .ephemeralContactIDs) ?? []
    bluetoothContactIDs =
      try values.decodeIfPresent([String].self, forKey: .bluetoothContactIDs) ?? []
    activeConversationIDs =
      try values.decodeIfPresent([String].self, forKey: .activeConversationIDs) ?? []
    blockedContacts =
      try values.decodeIfPresent([PersistedBlockedContact].self, forKey: .blockedContacts) ?? []
    myName = try values.decodeIfPresent(String.self, forKey: .myName) ?? ""
    conversationSettings = try values.decodeIfPresent(
      PersistedConversationSettings.self, forKey: .conversationSettings)
    ownDevices = try values.decodeIfPresent([OwnDevice].self, forKey: .ownDevices) ?? []
  }

  func encode(to encoder: Encoder) throws {
    var values = encoder.container(keyedBy: CodingKeys.self)
    try values.encode(contacts, forKey: .contacts)
    if messagesMoved {
      try values.encode(Self.movedMarker, forKey: .conversations)
      if !conversations.isEmpty { try values.encode(conversations, forKey: .strayConversations) }
    } else {
      try values.encode(conversations, forKey: .conversations)
    }
    try values.encode(groupConversations, forKey: .groupConversations)
    try values.encode(ephemeralContactIDs, forKey: .ephemeralContactIDs)
    try values.encode(bluetoothContactIDs, forKey: .bluetoothContactIDs)
    try values.encode(activeConversationIDs, forKey: .activeConversationIDs)
    try values.encode(blockedContacts, forKey: .blockedContacts)
    try values.encode(myName, forKey: .myName)
    try values.encodeIfPresent(conversationSettings, forKey: .conversationSettings)
    if !ownDevices.isEmpty { try values.encode(ownDevices, forKey: .ownDevices) }
  }
}

/// One recoverable full save. It is sealed before the store is replaced, so
/// startup can finish an interrupted commit.
struct PersistedStateTransaction: Codable {
  let bulk: PersistedState
}

nonisolated struct EncryptedStoreIO {
  let write: (Data, URL, Data.WritingOptions) throws -> Void
  let remove: (URL) throws -> Void

  static func live() -> EncryptedStoreIO {
    EncryptedStoreIO(
      write: { try $0.write(to: $1, options: $2) },
      remove: { try FileManager.default.removeItem(at: $0) })
  }
}

nonisolated struct EncryptedStore {
  private let key: SymmetricKey
  private let url: URL?
  private let io: EncryptedStoreIO

  var isDefaultStore: Bool {
    guard let url,
      let base = try? FileManager.default.url(
        for: .applicationSupportDirectory, in: .userDomainMask,
        appropriateFor: nil, create: true)
    else { return false }
    return url == base.appendingPathComponent("pigeon.store")
  }

  init(key: SymmetricKey) {
    self.init(key: key, fileName: "pigeon.store")
  }

  init(key: SymmetricKey, fileName: String) {
    self.key = key
    let base = try? FileManager.default.url(
      for: .applicationSupportDirectory,
      in: .userDomainMask,
      appropriateFor: nil,
      create: true)
    self.url = base?.appendingPathComponent(fileName)
    self.io = .live()
  }

  init(key: SymmetricKey, url: URL) {
    self.init(key: key, optionalURL: url, io: .live())
  }

  init(key: SymmetricKey, url: URL, io: EncryptedStoreIO) {
    self.init(key: key, optionalURL: url, io: io)
  }

  private init(key: SymmetricKey, optionalURL: URL?, io: EncryptedStoreIO) {
    self.key = key
    self.url = optionalURL
    self.io = io
  }

  func companion(suffix: String) -> EncryptedStore {
    let companionURL = url.map { storeURL in
      storeURL.deletingLastPathComponent()
        .appendingPathComponent(storeURL.lastPathComponent + suffix)
    }
    return EncryptedStore(
      key: key,
      optionalURL: companionURL,
      io: io)
  }

  /// Where the engine keeps its vault, beside this store.
  var engineDirectory: URL? {
    url.map { storeURL in
      storeURL.deletingLastPathComponent()
        .appendingPathComponent(
          storeURL.lastPathComponent + EngineVault.companionSuffix, isDirectory: true)
    }
  }

  func engineVault(
    identity: any PlatformIdentity, checkpoints: any CheckpointStore
  ) throws -> EngineVault {
    guard let engineDirectory else { throw EncryptedStoreError.locationUnavailable }
    return EngineVault(
      directory: engineDirectory, key: key, identity: identity, checkpoints: checkpoints,
      moved: companion(suffix: MovedEngineState.companionSuffix),
      hadState: isDefaultStore && CoreCheckpointStore.hasCheckpointEvidence)
  }

  /// Sealed attachments, in a directory beside this store and under its key.
  func mediaStore() -> MediaStore? {
    url.map { storeURL in
      MediaStore(
        key: key,
        directory: storeURL.deletingLastPathComponent()
          .appendingPathComponent(storeURL.lastPathComponent + ".media", isDirectory: true))
    }
  }

  /// Returns `nil` only when no store exists. An inaccessible, unauthentic, or
  /// malformed blob is an explicit error so callers never mistake data loss or
  /// a wrong key for first launch.
  func load<T: Decodable>(_: T.Type) throws(EncryptedStoreError) -> T? {
    guard let url else { throw EncryptedStoreError.locationUnavailable }
    guard FileManager.default.fileExists(atPath: url.path) else { return nil }
    let blob: Data
    do {
      blob = try Data(contentsOf: url)
    } catch {
      throw .unreadable(error)
    }
    let plaintext: Data
    do {
      plaintext = try SecretBox.open(blob, key: key)
    } catch {
      throw .authenticationFailed
    }
    do {
      return try JSONDecoder().decode(T.self, from: plaintext)
    } catch {
      throw .invalidPayload(error)
    }
  }

  /// Returns whether the write landed, so a caller that advanced state can tell
  /// it did not reach disk.
  ///
  /// File protection is `untilFirstUserAuthentication`, not `complete`, because
  /// Pigeon persists while the device is locked and a `complete` file cannot be
  /// written then. A failed save loses received messages and leaves the sealed
  /// MLS state behind the live state, which reuses message keys after a
  /// relaunch. Confidentiality comes from sealing under the presence-gated vault
  /// DEK, not from the file class.
  @discardableResult
  func save<T: Encodable>(_ value: T) -> Bool {
    guard let url,
      let plaintext = try? JSONEncoder().encode(value),
      let blob = try? SecretBox.seal(plaintext, key: key)
    else { return false }
    do {
      try io.write(
        blob, url, [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
      return true
    } catch {
      return false
    }
  }

  /// Deletes the temporary files that an app killed during a save left beside
  /// this store and its companions. Each is a sealed copy of what was saved.
  /// Call it only while nothing saves.
  func deleteAbandonedWrites() throws {
    guard let url else { return }
    let directory = url.deletingLastPathComponent()
    for name in try FileManager.default.contentsOfDirectory(atPath: directory.path)
    where name.hasPrefix(url.lastPathComponent + ".") && name.contains(".sb-") {
      try io.remove(directory.appendingPathComponent(name))
    }
  }

  @discardableResult
  func wipe() -> Bool {
    guard let url else { return false }
    guard FileManager.default.fileExists(atPath: url.path) else { return true }
    do {
      try io.remove(url)
      return true
    } catch {
      return false
    }
  }
}
