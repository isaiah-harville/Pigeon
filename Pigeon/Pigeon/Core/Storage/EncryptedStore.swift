import CryptoKit
import Foundation

enum EncryptedStoreError: Error {
  case locationUnavailable
  case unreadable
  case authenticationFailed
  case invalidPayload
}

struct PersistedContact: Codable {
  var name: String
  /// The contact's encoded version 4 card. Nil for a contact stored before
  /// post-quantum Pigeon, which cannot be carried forward.
  var contactCard: Data?
  var relayURLs: [String]
  var preferredRelayURL: String?
  var verifiedInPerson: Bool
  var requestState: ContactRequestState?
  var introductionSent: Int?
  var introductionReceived: Int?
  var requestCreatedAt: TimeInterval?
  var cardIssuedAt: UInt64?
}

extension PersistedContact {
  private enum CodingKeys: String, CodingKey {
    case name, contactCard, relayURLs, preferredRelayURL
    case verifiedInPerson, requestState, introductionSent, introductionReceived, requestCreatedAt
    case cardIssuedAt
  }

  /// Stores written before in-person verification was recorded lack
  /// `verifiedInPerson`; those contacts read as unverified so trust fails closed.
  /// Stores written before post-quantum Pigeon lack `contactCard`.
  init(from decoder: Decoder) throws {
    let values = try decoder.container(keyedBy: CodingKeys.self)
    name = try values.decode(String.self, forKey: .name)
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
  }
}

struct PersistedBlockedContact: Codable {
  var id: Data
  var name: String
}

struct PersistedState: Codable {
  var contacts: [PersistedContact] = []
  var conversations: [String: [ChatMessage]] = [:]
  var groupConversations: [String: GroupConversation] = [:]
  var ephemeralContactIDs: [String] = []
  var bluetoothContactIDs: [String] = []
  var activeConversationIDs: [String] = []
  var blockedContacts: [PersistedBlockedContact] = []
  var myName: String = ""
  /// Nil in a store written before chats had settings.
  var conversationSettings: PersistedConversationSettings?
}

/// Each chat's settings, keyed by `ConversationID.storageKey`.
struct PersistedConversationSettings: Codable {
  var entries: [String: ConversationSettings]
}

extension PersistedState {
  private enum CodingKeys: String, CodingKey {
    case contacts, conversations, groupConversations, ephemeralContactIDs, bluetoothContactIDs
    case activeConversationIDs, blockedContacts, myName, conversationSettings
  }

  init(from decoder: Decoder) throws {
    let values = try decoder.container(keyedBy: CodingKeys.self)
    contacts = try values.decodeIfPresent([PersistedContact].self, forKey: .contacts) ?? []
    conversations =
      try values.decodeIfPresent([String: [ChatMessage]].self, forKey: .conversations) ?? [:]
    groupConversations =
      try values.decodeIfPresent([String: GroupConversation].self, forKey: .groupConversations)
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
  }
}

struct PersistedSession: Codable {
  var pickle: Data?
  var pendingInitiation: Data?
  var lastInitiationIn: Data?
  var acceptedInitiationDigests: [Data]

  var isEmpty: Bool {
    pickle == nil && pendingInitiation == nil && lastInitiationIn == nil
      && acceptedInitiationDigests.isEmpty
  }

  init(
    pickle: Data?, pendingInitiation: Data?, lastInitiationIn: Data?,
    acceptedInitiationDigests: [Data]
  ) {
    self.pickle = pickle
    self.pendingInitiation = pendingInitiation
    self.lastInitiationIn = lastInitiationIn
    self.acceptedInitiationDigests = acceptedInitiationDigests
  }

  private enum CodingKeys: String, CodingKey {
    case pickle, pendingInitiation, lastInitiationIn, acceptedInitiationDigests
  }

  init(from decoder: Decoder) throws {
    let values = try decoder.container(keyedBy: CodingKeys.self)
    pickle = try values.decodeIfPresent(Data.self, forKey: .pickle)
    pendingInitiation = try values.decodeIfPresent(Data.self, forKey: .pendingInitiation)
    lastInitiationIn = try values.decodeIfPresent(Data.self, forKey: .lastInitiationIn)
    acceptedInitiationDigests =
      try values.decodeIfPresent([Data].self, forKey: .acceptedInitiationDigests) ?? []
  }
}

/// The retired store of an install from before post-quantum Pigeon. Its fields
/// exist so a save can overwrite them empty; nothing reads them.
struct PersistedCrypto: Codable {
  var olmAccountPickle: Data?
  var olmFallbackKey: Data?
  var fallbackRotatedAt: Double?
  var sessions: [String: PersistedSession] = [:]

  init() {}
}

/// One recoverable full-state generation. This record is sealed before either
/// split destination is replaced, so startup can finish an interrupted commit
/// without combining conversation state and ratchets from different saves.
struct PersistedStateTransaction: Codable {
  let bulk: PersistedState
  let crypto: PersistedCrypto
}

struct EncryptedStoreIO {
  let write: (Data, URL, Data.WritingOptions) throws -> Void
  let remove: (URL) throws -> Void

  static func live() -> EncryptedStoreIO {
    EncryptedStoreIO(
      write: { try $0.write(to: $1, options: $2) },
      remove: { try FileManager.default.removeItem(at: $0) })
  }
}

struct EncryptedStore {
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
  func load<T: Decodable>(_: T.Type) throws -> T? {
    guard let url else { throw EncryptedStoreError.locationUnavailable }
    guard FileManager.default.fileExists(atPath: url.path) else { return nil }
    let blob: Data
    do {
      blob = try Data(contentsOf: url)
    } catch {
      throw EncryptedStoreError.unreadable
    }
    let plaintext: Data
    do {
      plaintext = try SecretBox.open(blob, key: key)
    } catch {
      throw EncryptedStoreError.authenticationFailed
    }
    do {
      return try JSONDecoder().decode(T.self, from: plaintext)
    } catch {
      throw EncryptedStoreError.invalidPayload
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
