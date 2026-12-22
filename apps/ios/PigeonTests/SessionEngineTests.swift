import CryptoKit
import Foundation
import PigeonClientSDK
import PigeonFFI
import XCTest

@testable import Pigeon

/// One session over a fake engine, from its unlock to its history.
@MainActor
final class SessionEngineTests: XCTestCase {
  struct Fixture {
    let manager: SessionManager
    let store: EncryptedStore
    let bus: TestBus

    @MainActor var engine: FakeEngine { manager.engine as! FakeEngine }
    @MainActor var state: FakeClientState { bus.state(of: manager) }

    /// The same phone after its app was killed.
    @MainActor
    func relaunched() async throws -> SessionManager {
      bus.disconnect(manager)
      return try await launchSession(identity: manager.identity, store: store, bus: bus)
    }
  }

  private static let settings = [
    "pigeon.relay.urls", "pigeon.relay.disabled", "pigeon.relay.dropped",
    "pigeon.relay.signInRemoved", "pigeon.relay.incompatible",
    "pigeon.connectivity.enabled",
  ]
  private var saved: [Any?] = []

  override func setUp() async throws {
    saved = Self.settings.map { UserDefaults.standard.object(forKey: $0) }
    for key in Self.settings { UserDefaults.standard.removeObject(forKey: key) }
  }

  override func tearDown() async throws {
    for (key, value) in zip(Self.settings, saved) {
      UserDefaults.standard.set(value, forKey: key)
    }
  }

  func makeLocked(io: EncryptedStoreIO? = nil) throws -> Fixture {
    let bus = TestBus()
    let identity = try IdentityManager(store: InMemoryKeyStore(seed: randomSeed()))
    let url = FileManager.default.temporaryDirectory
      .appendingPathComponent("pigeon-session-\(UUID().uuidString).store")
    let store = EncryptedStore(
      key: SymmetricKey(size: .bits256), url: url, io: io ?? .live())
    addTeardownBlock { @MainActor in wipeStoreFamily(store) }
    return Fixture(manager: lockedSession(identity: identity, bus: bus), store: store, bus: bus)
  }

  func makeFixture() async throws -> Fixture {
    let fixture = try makeLocked()
    try await fixture.manager.attachStore(fixture.store)
    await fixture.bus.settle()
    return fixture
  }

  /// Adds someone in person whose app has already answered.
  func addPeer(_ name: String, to fixture: Fixture, relays: [String]? = nil) async throws
    -> Contact
  {
    let peer = try await launchSession(
      seed: randomSeed(), key: SymmetricKey(size: .bits256),
      file: "peer-\(UUID().uuidString).store", bus: fixture.bus)
    peer.setMyName(name)
    if let relays { peer.relayURLs = relays.compactMap(URL.init(string:)) }
    fixture.manager.addContact(try contactCard(peer), admission: .verifiedInPerson)
    peer.addContact(try contactCard(fixture.manager), admission: .verifiedInPerson)
    await fixture.bus.settle()
    return try XCTUnwrap(fixture.manager.contacts.first { $0.id == peer.memberID })
  }

  func testUnlockingOpensTheEngineBeforeItCompletes() async throws {
    let fixture = try await makeFixture()
    XCTAssertTrue(fixture.manager.isUnlocked)
    XCTAssertNotNil(fixture.manager.engine)
  }

  func testShareCardNamesThisDeviceByItsRootKey() async throws {
    let fixture = try await makeFixture()
    let root = fixture.manager.identity.publicKey
    let card = try XCTUnwrap(fixture.manager.myCard)
    XCTAssertEqual(card.memberID, try memberId(rootPublicKey: root))
    XCTAssertEqual(ContactCard(scanned: card.encoded()), card)
  }

  func testAnEventIsSavedBeforeItIsAcknowledgedAndADuplicateChangesNothing() async throws {
    let fixture = try await makeFixture()
    let contact = try await addPeer("Bob", to: fixture)
    let event = message("hello", from: contact)

    fixture.state.events = [event]
    fixture.manager.absorbEngineEvents()
    fixture.state.events = [event]
    let relaunched = try await fixture.relaunched()

    XCTAssertEqual(texts(relaunched, contact), ["hello"])
    XCTAssertTrue(fixture.state.events.isEmpty)
  }

  func testAnEventHistoryCannotSaveStaysWithTheEngineAndMessagingStops() async throws {
    var failing = false
    let fixture = try makeLocked(
      io: EncryptedStoreIO(
        write: { data, target, options in
          if failing { throw CocoaError(.fileWriteOutOfSpace) }
          try data.write(to: target, options: options)
        },
        remove: { target in try FileManager.default.removeItem(at: target) }))
    try await fixture.manager.attachStore(fixture.store)
    await fixture.bus.settle()
    let contact = try await addPeer("Bob", to: fixture)
    fixture.state.events = [message("hello", from: contact)]

    failing = true
    fixture.manager.absorbEngineEvents()
    await fixture.manager.connections?.settle()

    XCTAssertEqual(fixture.state.events.count, 1, "the engine keeps the only copy")
    XCTAssertFalse(fixture.manager.isPersistenceHealthy)
    XCTAssertFalse(fixture.engine.isStarted())

    failing = false
    let relaunched = try await fixture.relaunched()
    XCTAssertEqual(texts(relaunched, contact), ["hello"])
  }

  func testAnUnlockThatFailsPartWayStaysLockedAndCanBeRetried() async throws {
    let fixture = try makeLocked()
    var failing = true
    let open = fixture.manager.openEngine
    fixture.manager.openEngine = { session, store in
      if failing { throw MessagingError.Storage(message: "disk") }
      return try await open(session, store)
    }

    do {
      try await fixture.manager.attachStore(fixture.store)
      XCTFail("the engine did not open")
    } catch {}
    XCTAssertFalse(fixture.manager.isUnlocked, "the unlock screen stays up and shows the failure")

    failing = false
    try await fixture.manager.attachStore(fixture.store)
    XCTAssertTrue(fixture.manager.isUnlocked)
    XCTAssertTrue(fixture.manager.isPersistenceHealthy)
  }

  func testAStoreThatCannotBeWrittenStaysLocked() async throws {
    let fixture = try makeLocked(
      io: EncryptedStoreIO(
        write: { _, _, _ in throw CocoaError(.fileWriteOutOfSpace) },
        remove: { target in try FileManager.default.removeItem(at: target) }))
    do {
      try await fixture.manager.attachStore(fixture.store)
      XCTFail("nothing could be saved")
    } catch {}
    XCTAssertFalse(fixture.manager.isUnlocked)
    XCTAssertNil(fixture.manager.engine)
  }

  func testEventsLeftByACrashAreAppliedOnceOnTheNextUnlock() async throws {
    let fixture = try await makeFixture()
    let contact = try await addPeer("Bob", to: fixture)
    let sent = message("one", from: contact)
    guard case .message(let from, let id, _, _, _, _, _, _) = sent.body else { return }
    let edits = ["two", "three"].map { text in
      Event(
        id: UUID().uuidString,
        body: .messageEdited(
          from: from, editId: UUID().uuidString, messageId: id, text: text))
    }
    fixture.bus.disconnect(fixture.manager)
    fixture.state.events = [sent] + edits

    let relaunched = try await launchSession(
      identity: fixture.manager.identity, store: fixture.store, bus: fixture.bus)

    let received = try XCTUnwrap(relaunched.messages(with: contact).last { !$0.system })
    XCTAssertEqual(received.text, "three")
    XCTAssertEqual(received.edits?.earlierVersions, ["one", "two"])
  }

  func testAMessageShowsSentOnlyOnceARelayHasItAndThatSurvivesARelaunch() async throws {
    let fixture = try await makeFixture()
    let contact = try await addPeer("Bob", to: fixture)
    fixture.manager.setConnectivityEnabled(false)
    await fixture.manager.connections?.settle()

    fixture.manager.send("hello", to: contact)
    await fixture.bus.settle()
    let message = try XCTUnwrap(fixture.manager.messages(with: contact).last { !$0.system })
    XCTAssertEqual(message.delivery, .sending)

    fixture.state.emit(.sent(messageId: message.id.uuidString))
    fixture.manager.absorbEngineEvents()
    XCTAssertEqual(
      try SessionPersistence().attach(fixture.store).conversations[contact.id]?.last?.delivery,
      .sent)
  }

  func testAMessageWaitingForTheContactsAppIsNotMarkedAsFailed() async throws {
    let fixture = try await makeFixture()
    let stranger = try PigeonContactCard(
      rootPublicKey: MLDSA65.PrivateKey().publicKey.rawRepresentation, name: "Carol",
      relayURLs: ["wss://carol.example/ws"])
    XCTAssertTrue(
      fixture.manager.addContact(ContactCard(card: stranger), admission: .outgoingRequest))
    let contact = try XCTUnwrap(fixture.manager.contacts.first)

    fixture.manager.send("introduction", to: contact)
    fixture.manager.reconcileDeliveryStatuses(now: Date() + 3_600)

    XCTAssertEqual(
      fixture.manager.messages(with: contact).last { !$0.system }?.delivery, .sending)
  }

  func testAFirstMessageRequestCarriesNoAttachments() async throws {
    let fixture = try await makeFixture()
    let contact = try await addPeer("Bob", to: fixture)
    XCTAssertTrue(fixture.manager.beginMessageRequest(to: contact.id))
    XCTAssertThrowsError(
      try fixture.manager.send(
        "hi", attachments: [], includingLocation: false, replySnippet: nil, to: contact)
    ) { error in
      XCTAssertEqual(error as? AttachmentSendError, .requestPending)
    }
  }

  func testAJoinRequestNamesAKnownContactAndShowsTheirSafetyNumber() async throws {
    let fixture = try await makeFixture()
    let contact = try await addPeer("Bob", to: fixture)

    let known = fixture.manager.joinRequester(contact.id.hexEncoded)
    XCTAssertEqual(known.contact?.id, contact.id)
    XCTAssertEqual(known.safetyNumber, fixture.manager.safetyNumber(with: contact))

    let stranger = Data(repeating: 7, count: contact.id.count).hexEncoded
    let unknown = fixture.manager.joinRequester(stranger)
    XCTAssertNil(unknown.contact)
    XCTAssertEqual(unknown.safetyNumber.filter(\.isNumber).count, 60)
    XCTAssertNotEqual(unknown.safetyNumber, known.safetyNumber)
  }

  func message(_ text: String, from contact: Contact) -> Event {
    Event(
      id: UUID().uuidString,
      body: .message(
        from: ContactRef(memberId: contact.id.hexEncoded, name: contact.displayName),
        messageId: UUID().uuidString, text: text, request: false,
        sentAtMs: Date().unixMilliseconds, replyQuote: nil, linkPreview: nil, attachments: []))
  }

  func texts(_ manager: SessionManager, _ contact: Contact) -> [String] {
    manager.messages(with: contact).filter { !$0.system }.map(\.text)
  }
}
