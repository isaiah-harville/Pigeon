import CryptoKit
import Foundation
import PigeonClientSDK
import XCTest

@testable import Pigeon

/// What iCloud keeps for one person, with the failures it can have.
actor FakeCloud: HistoryStore {
  /// Nil where an entry was, so that a cursor stays good.
  private(set) var journal: [HistoryEntry?] = []
  private var media: [Data: Data] = [:]
  private var copies: [Data: RecoveryCopy] = [:]
  private var account = "ada"
  private var failure: HistoryStoreError?
  private var isErased = false
  private var isFull = false
  private var callsLeft: Int?
  private var waiting: [CheckedContinuation<Void, Never>] = []
  private var isHeld = false
  private(set) var calls = 0

  var entryCount: Int { Set(journal.compactMap { $0?.name }).count }
  var mediaCount: Int { media.count }
  var copyCount: Int { copies.count }
  var isEmpty: Bool { entryCount == 0 && media.isEmpty }

  func fail(with failure: HistoryStoreError?) { self.failure = failure }
  /// Can still be read, but takes nothing more.
  func fill(_ isFull: Bool) { self.isFull = isFull }
  func signIn(as account: String) { self.account = account }
  func erase() {
    journal = journal.map { _ in nil }
    (media, copies) = ([:], [:])
    isErased = true
  }
  /// Answers `calls` more, then none, as when the app dies there.
  func stop(after calls: Int?) { callsLeft = calls }
  func hold() { isHeld = true }
  func release() {
    isHeld = false
    for one in waiting { one.resume() }
    waiting = []
  }

  private func answer() async throws {
    calls += 1
    if isHeld { await withCheckedContinuation { waiting.append($0) } }
    if let failure { throw failure }
    if let left = callsLeft {
      guard left > 0 else { throw HistoryStoreError.Unavailable(message: "no network") }
      callsLeft = left - 1
    }
  }

  private func data() async throws {
    try await answer()
    if isErased { throw HistoryStoreError.Erased }
  }

  private func room() async throws {
    try await data()
    if isFull { throw HistoryStoreError.Full }
  }

  func owner() async throws -> Data {
    try await answer()
    return Data(account.utf8)
  }
  func restore() async throws {
    try await answer()
    isErased = false
  }
  func put(entries: [HistoryEntry]) async throws {
    try await room()
    journal += entries
  }
  func remove(names: [Data]) async throws {
    try await data()
    journal = journal.map { $0.flatMap { names.contains($0.name) ? nil : $0 } }
  }
  func changes(since: Data?) async throws -> HistoryChanges {
    try await data()
    let start = since.flatMap { Int(String(decoding: $0, as: UTF8.self)) } ?? 0
    return HistoryChanges(
      entries: journal.dropFirst(start).compactMap(\.self),
      cursor: Data(String(journal.count).utf8),
      more: false)
  }
  func putMedia(id: Data, sealed: Data) async throws {
    try await room()
    media[id] = sealed
  }
  func media(id: Data) async throws -> Data? {
    try await data()
    return media[id]
  }
  func removeMedia(ids: [Data]) async throws {
    try await data()
    for id in ids { media[id] = nil }
  }
  func clear() async throws {
    try await data()
    journal = journal.map { _ in nil }
    media = [:]
  }
  func recoveryCopies() async throws -> [RecoveryCopy] {
    try await data()
    return Array(copies.values)
  }
  func putRecoveryCopy(_ copy: RecoveryCopy) async throws {
    try await room()
    copies[copy.name] = copy
  }
  func removeRecoveryCopies(names: [Data]) async throws {
    try await data()
    for name in names { copies[name] = nil }
  }
}

/// iCloud Keychain, which devices share or do not.
nonisolated final class FakeCloudKeys: HistoryKeyStore, @unchecked Sendable {
  private let lock = NSLock()
  private var keys: [Data: Data] = [:]
  private var isLocked = false
  private var refusesNewKeys = false

  func refuseNewKeys(_ refuses: Bool) { lock.withLock { refusesNewKeys = refuses } }
  func lockPhone(_ locked: Bool) { lock.withLock { isLocked = locked } }

  private func open<Value>(_ use: () -> Value) throws -> Value {
    try lock.withLock {
      if isLocked { throw HistoryStoreError.KeysUnavailable }
      return use()
    }
  }

  func allKeys() throws -> [Data] { try open { Array(keys.values) } }
  func addKey(id: Data, key: Data) throws {
    guard !(lock.withLock { refusesNewKeys }) else {
      throw HistoryStoreError.Unavailable(message: "no new key")
    }
    try open { keys[id] = key }
  }
  func removeKey(id: Data) throws { try open { keys[id] = nil } }
}

/// One phone with the real engine. It outlives its app, which a test can end
/// and launch again. It has no relays, so nothing connects.
@MainActor
final class CloudPhone {
  let cloud: FakeCloud
  let keys: FakeCloudKeys
  let store: EncryptedStore
  private var running: SessionManager?
  var quiet: Duration = .seconds(3_600)
  private let seed = randomSeed()
  private let directory = FileManager.default.temporaryDirectory
    .appendingPathComponent("cloud-phone-\(UUID().uuidString)", isDirectory: true)

  init(_ cloud: FakeCloud, keys: FakeCloudKeys, cut: PowerCut? = nil) throws {
    self.cloud = cloud
    self.keys = keys
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    store = EncryptedStore(
      key: SymmetricKey(size: .bits256), url: directory.appendingPathComponent("phone.store"),
      io: cut?.io ?? .live())
  }

  func locked() throws -> SessionManager {
    let session = SessionManager(
      identity: try IdentityManager(store: InMemoryKeyStore(seed: seed)), background: nil
    ) { session, store in
      let provider = session.makeCoreIdentityProvider(session.identity)
      session.coreIdentityProvider = provider
      return try await EngineLauncher(session: session, store: store, identity: provider).open()
    }
    session.useSeededScopedKeys(seed)
    session.cloudHistory = CloudHistory(
      HistoryCloud(keys: keys, store: cloud, watch: {}, isChange: { $0["history"] != nil }),
      quiet: quiet)
    return session
  }

  func launch() async throws -> SessionManager {
    let session = try locked()
    try await session.attachStore(store)
    running = session
    return session
  }

  func erase() { try? FileManager.default.removeItem(at: directory) }
}

@MainActor
class CloudHistoryTestCase: XCTestCase {
  private static let settings = [
    "pigeon.relay.urls", "pigeon.relay.disabled", "pigeon.connectivity.enabled",
  ]
  private var saved: [Any?] = []
  private var phones: [CloudPhone] = []
  let cloud = FakeCloud()
  let keys = FakeCloudKeys()

  override func setUp() async throws {
    saved = Self.settings.map { UserDefaults.standard.object(forKey: $0) }
    ConnectivitySettings.setEnabled(true)
    RelaySettings.setEntries(
      RelaySettings.entries().map { RelayEntry(url: $0.url, enabled: false) })
  }

  override func tearDown() async throws {
    for phone in phones { phone.erase() }
    for (key, value) in zip(Self.settings, saved) {
      UserDefaults.standard.set(value, forKey: key)
    }
  }

  func phone(keys: FakeCloudKeys? = nil, cut: PowerCut? = nil) throws -> CloudPhone {
    let phone = try CloudPhone(cloud, keys: keys ?? self.keys, cut: cut)
    phones.append(phone)
    return phone
  }

  /// Someone whose phone is off, so what is sent to them waits.
  func addBob(to session: SessionManager) throws -> Contact {
    let bob = lockedSession(
      identity: try IdentityManager(store: InMemoryKeyStore(seed: randomSeed())), bus: TestBus())
    bob.relayURLs = []
    bob.myName = "Bob"
    XCTAssertTrue(session.addContact(try contactCard(bob), admission: .verifiedInPerson))
    return try XCTUnwrap(session.contacts.first { $0.id == bob.memberID })
  }

  func texts(_ session: SessionManager, _ contactID: Data) -> [String] {
    session.conversationStore.messages(for: contactID).filter { !$0.system }.map(\.text)
  }

  func iCloud(_ session: SessionManager) throws -> CloudHistory {
    try XCTUnwrap(session.cloudHistory)
  }

  /// What a new phone of the same person gets out of the cloud.
  func newPhoneSees() async throws -> SessionManager {
    let session = try await phone().launch()
    try await iCloud(session).turnOn()
    return session
  }
}
