import PigeonClientSDK
import XCTest

@testable import Pigeon

/// The real client, once a contact linked a second device. It says so in an
/// event, and names their chat by a person id from then on.
nonisolated final class LinkedContactClient: MessagingClient, @unchecked Sendable {
  private var device = ""
  private var person = ""
  private var isHeard = false
  /// Fails the acknowledgment, as a crash before it does.
  var failsAck = false

  convenience init(
    _ client: any MessagingClientProtocol, device: Data, person: Data, isHeard: Bool
  ) {
    guard let client = client as? MessagingClient else { fatalError("not the real client") }
    self.init(unsafeFromHandle: client.uniffiCloneHandle())
    self.device = device.hexEncoded
    self.person = person.hexEncoded
    self.isHeard = isHeard
  }

  private var chat: HistoryConversation { .direct(person: .account(accountId: person)) }
  private var formerChat: HistoryConversation { .direct(person: .device(memberId: device)) }

  override func nextEvent() throws -> Event? {
    guard isHeard else {
      return Event(
        id: "renamed", body: .person(event: .conversationRenamed(from: device, to: person)))
    }
    return try super.nextEvent()
  }

  override func ack(id: String) throws {
    guard id == "renamed" else { return try super.ack(id: id) }
    if failsAck { throw MessagingError.Storage(message: "stopped") }
    isHeard = true
  }

  override func contacts() throws -> [PigeonClientSDK.Contact] {
    try super.contacts().map { contact in
      var contact = contact
      if contact.memberId == device { contact.conversationId = person }
      return contact
    }
  }

  override func person(personId: String) throws -> Person? {
    guard personId == person else { return try super.person(personId: personId) }
    let isVerified = try contacts().first { $0.memberId == device }?.trust == .verifiedInPerson
    return Person(
      personId: person, account: nil, devices: [], isVerified: isVerified, list: nil)
  }

  override func historyConversations() throws -> [HistoryConversation] {
    try super.historyConversations().map { $0 == formerChat ? chat : $0 }
  }

  override func historyMessages(
    conversation: HistoryConversation, before: Data?, limit: UInt32
  ) throws -> [HistoryMessage] {
    try super.historyMessages(
      conversation: conversation == chat ? formerChat : conversation, before: before,
      limit: limit
    ).map { message in
      var message = message
      if message.conversation == formerChat { message.conversation = chat }
      return message
    }
  }
}

/// What the app kept from a released version, when a contact links a second
/// device.
@MainActor
final class PersonUpgradeTests: XCTestCase {
  private static let person = Data(repeating: 0x5A, count: 32)
  private var state: ReleasedState!
  private var connectivity = true

  override func setUp() async throws {
    connectivity = ConnectivitySettings.isEnabled
    ConnectivitySettings.setEnabled(false)
  }

  override func tearDown() async throws {
    ConnectivitySettings.setEnabled(connectivity)
    wipeStoreFamily(try state.store(io: .live()))
  }

  /// All that the app keeps about chats and people, with `bob` under `name`.
  private struct Phone: Equatable {
    var direct: [Data: [ChatMessage]]
    var groups: [Data: [GroupChatEntry]]
    var settings: [ConversationID: ConversationSettings]
    var unread: [ConversationID: Int]
    var names: [Data: String]
    var verified: [Data: Bool]
    var chats: Set<Data>

    @MainActor
    init(_ session: SessionManager, renaming bob: Data, to name: Data) {
      func id(_ id: Data) -> Data { id == bob ? name : id }
      func chat(_ chat: ConversationID) -> ConversationID {
        chat == .direct(bob) ? .direct(name) : chat
      }
      direct = Dictionary(
        uniqueKeysWithValues: session.conversationStore.conversations.map { (id($0), $1) })
      groups = session.groupConversations.mapValues(\.messages)
      settings = Dictionary(
        uniqueKeysWithValues: session.conversationSettings.entries.map { (chat($0), $1) })
      unread = Dictionary(
        uniqueKeysWithValues: session.contacts.map { contact in
          (.direct(id(contact.id)), session.unreadCount(.direct(contact.id)))
        })
      names = Dictionary(
        uniqueKeysWithValues: session.contacts.map { (id($0.id), $0.displayName) })
      verified = Dictionary(
        uniqueKeysWithValues: session.contacts.map { (id($0.id), $0.verifiedInPerson) })
      chats = Set(session.activeConversationIDs.map(id))
    }
  }

  func testAReleasedPhoneKeepsAChatWhoseContactLinksASecondDevice() async throws {
    for version in ReleasedState.versions {
      let (bob, before) = try await updated(version)

      let first = try await unlock(isHeard: false)
      XCTAssertEqual(first.knownContact(bob)?.id, Self.person)
      XCTAssertEqual(Phone(first, renaming: bob, to: Self.person), before, version)
      first.releaseEngine()

      let second = try await unlock(isHeard: true)
      XCTAssertEqual(Phone(second, renaming: bob, to: Self.person), before, version)
      XCTAssertEqual(second.knownContact(bob)?.devices, [bob])
      second.releaseEngine()
      wipeStoreFamily(try state.store(io: .live()))
    }
  }

  func testAMoveThatWasNotAcknowledgedIsDoneAgain() async throws {
    let (bob, before) = try await updated("2.6.2")
    let dying = try session(isHeard: false, failsAck: true)
    try? await dying.attachStore(try state.store(io: .live()))
    dying.releaseEngine()

    let after = try await unlock(isHeard: false)
    XCTAssertEqual(Phone(after, renaming: bob, to: Self.person), before)
    after.releaseEngine()
  }

  func testAMoveCutShortAtAnyWriteFinishesAtTheNextUnlock() async throws {
    for landing in [false, true] {
      for kill in 1... {
        let (bob, before) = try await updated("2.6.2")
        let power = PowerCut(at: kill, landing: landing)
        let dying = try session(isHeard: false)
        try? await dying.attachStore(try state.store(io: power.io))
        dying.releaseEngine()
        guard power.happened else {
          XCTAssertGreaterThan(kill, 2)
          break
        }
        let after = try await unlock(isHeard: false)
        XCTAssertEqual(Phone(after, renaming: bob, to: Self.person), before, "write \(kill)")
        after.releaseEngine()
      }
    }
  }

  /// A phone that updated, with what its user set in Bob's chat since.
  private func updated(_ version: String) async throws -> (Data, Phone) {
    state = try ReleasedState.fixture(version)
    try state.install()
    let session = try state.session()
    try await session.attachStore(try state.store(io: .live()))
    let bob = try XCTUnwrap(session.knownContact(state.bob))
    session.renameContact(bob, to: "Bobby")
    session.mute(.direct(bob.id), for: .always)
    session.setPinned(true, .direct(bob.id))
    session.setReadReceipts(false, for: .direct(bob.id))
    session.markRead(.direct(bob.id))
    session.markUnread(.direct(bob.id))
    session.setArchived(true, .direct(bob.id))
    let phone = Phone(session, renaming: bob.id, to: Self.person)
    session.releaseEngine()
    return (bob.id, phone)
  }

  private func session(isHeard: Bool, failsAck: Bool = false) throws -> SessionManager {
    let bob = state.bob
    return try state.session { engine in
      let client = LinkedContactClient(
        engine, device: bob, person: Self.person, isHeard: isHeard)
      client.failsAck = failsAck
      return client
    }
  }

  private func unlock(isHeard: Bool) async throws -> SessionManager {
    let session = try session(isHeard: isHeard)
    try await session.attachStore(try state.store(io: .live()))
    return session
  }
}
