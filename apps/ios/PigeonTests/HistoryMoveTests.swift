import PigeonClientSDK
import XCTest

@testable import Pigeon

/// Fails or changes one call of the real client.
nonisolated final class FaultyClient: MessagingClient, @unchecked Sendable {
  enum Fault { case importing, readingBack, shorter, correcting, withoutNotes }
  var fault: Fault?

  convenience init(_ client: any MessagingClientProtocol, fault: Fault) {
    guard let client = client as? MessagingClient else { fatalError("not the real client") }
    self.init(unsafeFromHandle: client.uniffiCloneHandle())
    self.fault = fault
  }

  private func fail(on fault: Fault) throws {
    if self.fault == fault { throw MessagingError.Storage(message: "the disk is full") }
  }

  override func importHistory(import history: HistoryImport) throws {
    try fail(on: .importing)
    try super.importHistory(import: history)
  }

  override func historyMessages(
    conversation: HistoryConversation, before: Data?, limit: UInt32
  ) throws -> [HistoryMessage] {
    try fail(on: .readingBack)
    var messages = try super.historyMessages(
      conversation: conversation, before: before, limit: limit)
    if fault == .shorter || fault == .correcting, !messages.isEmpty {
      messages.removeLast()
    }
    return messages
  }

  override func historyNotes() throws -> [HistoryNote] {
    fault == .withoutNotes ? [] : try super.historyNotes()
  }

  override func changeHistoryNotes(put: [HistoryNote], deleted: [HistoryNoteRef]) throws {
    try fail(on: .correcting)
    try super.changeHistoryNotes(put: put, deleted: deleted)
  }
}

/// Moving the messages of a released app into the client's history.
@MainActor
final class HistoryMoveTests: XCTestCase {
  private var state: ReleasedState!
  private var connectivity = true

  override func setUp() async throws {
    connectivity = ConnectivitySettings.isEnabled
    ConnectivitySettings.setEnabled(false)
    state = try ReleasedState.fixture("2.6.2")
    try state.install()
  }

  override func tearDown() async throws {
    ConnectivitySettings.setEnabled(connectivity)
    wipeStoreFamily(try state.store(io: .live()))
  }

  /// Everything a store says about its chats, whatever holds the messages.
  private struct Phone: Equatable {
    var direct: [Data: [ChatMessage]]
    var groups: [Data: [GroupChatEntry]]
    var settings: ConversationSettingsBook
    var unread: [ConversationID: Int]
    var chats: Set<Data>

    @MainActor
    init(_ session: SessionManager) {
      direct = session.conversationStore.conversations.mapValues { messages in
        messages.map { message in
          var message = message
          message.kept = nil
          return message
        }
      }.filter { !$0.value.isEmpty }
      groups = session.groupConversations.mapValues { conversation in
        conversation.messages.map { entry in
          var entry = entry
          entry.kept = nil
          return entry
        }
      }.filter { !$0.value.isEmpty }
      settings = session.conversationSettings
      unread = Dictionary(
        uniqueKeysWithValues: (direct.keys.map(ConversationID.direct)
          + groups.keys.map(ConversationID.group)).map { ($0, session.unreadCount($0)) })
      chats = session.activeConversationIDs
    }
  }

  /// What the app shows of the store before anything moves, once it marked the
  /// messages that ran out of time, as every unlock does.
  private func before() throws -> Phone {
    let session = try state.session()
    session.restoreLoadedState(try SessionPersistence().attach(try state.store(io: .live())))
    session.expireStaleDeliveries(now: session.clock())
    session.contacts.removeAll { $0.requestState == .outgoing }
    session.reconcileDeliveryStatuses(now: session.clock())
    return Phone(session)
  }

  private func unlock(
    _ fault: FaultyClient.Fault? = nil, io: EncryptedStoreIO = .live()
  ) async throws -> SessionManager {
    let session = try state.session { client in
      fault.map { FaultyClient(client, fault: $0) } ?? client
    }
    do {
      try await session.attachStore(try state.store(io: io))
    } catch {
      session.releaseEngine()
      throw error
    }
    return session
  }

  private func fill(_ change: (inout PersistedState) -> Void) throws {
    let store = try state.store(io: .live())
    var saved = try XCTUnwrap(store.load(PersistedState.self))
    change(&saved)
    XCTAssertTrue(store.save(saved))
  }

  private func assertSame(
    _ session: SessionManager, _ expected: Phone, _ what: String, line: UInt = #line
  ) {
    let found = Phone(session)
    for (id, messages) in expected.direct {
      for (one, other) in zip(messages, found.direct[id] ?? []) where one != other {
        return XCTFail("\(what): \(one) became \(other)", line: line)
      }
    }
    for (id, entries) in expected.groups {
      for (one, other) in zip(entries, found.groups[id] ?? []) where one != other {
        return XCTFail("\(what): \(one) became \(other)", line: line)
      }
    }
    XCTAssertEqual(
      found.direct.mapValues(\.count), expected.direct.mapValues(\.count), what, line: line)
    XCTAssertEqual(
      found.groups.mapValues(\.count), expected.groups.mapValues(\.count), what, line: line)
    XCTAssertTrue(
      found == expected, "\(what): settings, unread counts, or chats differ", line: line)
  }

  func testARandomMixOfMessagesIsTheSameAfterTheMoveAndAfterEachRelaunch() async throws {
    for seed in UInt64(1)...6 {
      try state.install()
      var mix = RandomChats(state: state, seed: seed)
      try fill { mix.fill(&$0) }
      let expected = try before()
      XCTAssertGreaterThan(expected.direct.values.map(\.count).reduce(0, +), 300)
      for launch in 1...3 {
        let session = try await unlock()
        assertSame(session, expected, "seed \(seed), launch \(launch)")
        session.releaseEngine()
      }
      let left = try XCTUnwrap(try state.store(io: .live()).load(PersistedState.self))
      XCTAssertTrue(left.messagesMoved)
      XCTAssertEqual(Set(left.conversations.keys), mix.strayChats, "they stay in the store")
      XCTAssertTrue(left.groupConversations.values.allSatisfy(\.group.messages.isEmpty))
    }
  }

  func testAMoveThatFailsAtAnyStepLeavesTheStoreAsItWasAndWorksTheNextTime() async throws {
    var mix = RandomChats(state: state, seed: 7)
    try fill { mix.fill(&$0) }
    let expected = try before()
    let url = try XCTUnwrap(state.store(io: .live()).engineDirectory).path
      .dropLast(EngineVault.companionSuffix.count)
    let old = try Data(contentsOf: URL(fileURLWithPath: String(url)))
    for fault in [FaultyClient.Fault.importing, .readingBack, .correcting, .withoutNotes] {
      do {
        _ = try await unlock(fault)
        XCTFail("\(fault) went unnoticed")
      } catch {}
      XCTAssertEqual(try Data(contentsOf: URL(fileURLWithPath: String(url))), old, "\(fault)")
    }
    let session = try await unlock()
    assertSame(session, expected, "after every failure")
    session.releaseEngine()
  }

  func testAMessageThatHistoryDoesNotGiveBackIsKeptWhole() async throws {
    let expected = try before()
    let session = try await unlock(.shorter)
    assertSame(session, expected, "history gives back one message fewer")
    session.releaseEngine()
  }

  func testAFullDiskKeepsTheOldStoreAndShowsAFailure() async throws {
    let expected = try before()
    let full = EncryptedStoreIO(
      write: { _, _, _ in throw CocoaError(.fileWriteOutOfSpace) },
      remove: { try FileManager.default.removeItem(at: $0) })
    do {
      _ = try await unlock(io: full)
      XCTFail("the move cannot have ended")
    } catch {}
    assertSame(try await unlock(), expected, "with room again")
  }

  func testADamagedStoreIsRefusedAndNothingIsWritten() async throws {
    let store = try state.store(io: .live())
    let file = try XCTUnwrap(store.engineDirectory).deletingLastPathComponent()
      .appendingPathComponent(state.file)
    var damaged = try Data(contentsOf: file)
    damaged[damaged.count / 2] ^= 1
    try damaged.write(to: file)
    do {
      _ = try await unlock()
      XCTFail("a damaged store opened")
    } catch {}
    XCTAssertEqual(try Data(contentsOf: file), damaged)
    XCTAssertFalse(try state.filesOnDisk().contains { $0.hasSuffix(".transaction") })
  }

  func testDamagedHistoryIsRefusedAndKept() async throws {
    try await unlock().releaseEngine()
    let vault = try XCTUnwrap(state.store(io: .live()).engineDirectory)
    let database = try XCTUnwrap(
      FileManager.default.contentsOfDirectory(atPath: vault.path)
        .first { $0.contains("history") && !$0.hasSuffix("-wal") && !$0.hasSuffix("-shm") })
    let file = vault.appendingPathComponent(database)
    for suffix in ["-wal", "-shm"] {
      try? FileManager.default.removeItem(atPath: file.path + suffix)
    }
    let damaged = Data(repeating: 7, count: 8_192)
    try damaged.write(to: file)
    do {
      _ = try await unlock()
      XCTFail("damaged history opened as an empty one")
    } catch {}
    XCTAssertEqual(try Data(contentsOf: file), damaged)
  }

  /// Versions 2.4 to 2.6 read `conversations` as messages by chat.
  func testAnEarlierVersionRefusesTheStoreInsteadOfShowingEmptyChats() async throws {
    struct Earlier: Decodable { let conversations: [String: [ChatMessage]] }
    let store = try state.store(io: .live())
    XCTAssertNotNil(try store.load(Earlier.self))
    try await unlock().releaseEngine()
    XCTAssertThrowsError(try store.load(Earlier.self))
  }

  func testNothingInAnEphemeralChatReachesHistory() async throws {
    try fill { saved in
      saved.ephemeralContactIDs = [state.carol.base64EncodedString()]
      saved.conversations[state.carol.base64EncodedString()] = nil
    }
    let session = try await unlock()
    let carol = try XCTUnwrap(session.contacts.first { $0.id == state.carol })
    session.send("not for long", to: carol)
    XCTAssertEqual(session.messages(with: carol).map(\.text), ["not for long"])
    let engine = try XCTUnwrap(session.engine)
    let chat = ConversationID.direct(carol.id).inHistory
    XCTAssertEqual(
      try engine.historyMessages(conversation: chat, before: nil, limit: .max).count, 0)
    XCTAssertFalse(try engine.historyNotes().contains { $0.conversation == chat })
    session.releaseEngine()
    let relaunched = try await unlock()
    XCTAssertTrue(relaunched.messages(with: carol).isEmpty)
    relaunched.releaseEngine()
  }

  func testSendingAnEphemeralMessageAgainWritesNothingAfterTheChatIsOrdinary() async throws {
    let session = try await unlock()
    let bob = try XCTUnwrap(session.contacts.first { $0.id == state.bob })
    session.setEphemeral(true, for: bob)
    session.send("not for long", to: bob)
    let secret = try XCTUnwrap(session.messages(with: bob).last)
    session.setDelivery(.failed, messageID: secret.id, contactID: bob.id)
    session.setEphemeral(false, for: bob)
    session.resend(secret, to: bob)
    XCTAssertTrue(session.isPersistenceHealthy)
    session.releaseEngine()

    let relaunched = try await unlock()
    XCTAssertFalse(relaunched.messages(with: bob).contains { $0.text == "not for long" })
    relaunched.releaseEngine()
  }

  func testASettingChangedWhileTheEngineIsClosedIsSaved() async throws {
    let session = try await unlock()
    let bob = ConversationID.direct(state.bob)
    session.releaseEngine()
    session.setPinned(true, bob)
    XCTAssertTrue(session.isPersistenceHealthy)

    let relaunched = try await unlock()
    XCTAssertTrue(relaunched.isPinned(bob))
    XCTAssertFalse(relaunched.messages(with: try XCTUnwrap(relaunched.contacts.first)).isEmpty)
    relaunched.releaseEngine()
  }

  /// A message kept whole beside history must not come back from its note.
  func testADeletionCutShortLeavesNoWholeCopy() async throws {
    let session = try await unlock()
    let bob = try XCTUnwrap(session.contacts.first { $0.id == state.bob })
    let message = try XCTUnwrap(session.messages(with: bob).first { $0.kept != nil })
    session.conversationStore.mutate(messageID: message.id, contactID: bob.id) {
      $0.text = "kept whole"
      $0.kept?.differs = true
    }
    XCTAssertTrue(session.persist())
    let row = try XCTUnwrap(session.conversationStore.message(id: message.id, for: bob.id)?.kept)
    XCTAssertTrue(session.deleteFromHistory(row, noteID: message.noteID, in: .direct(bob.id)))
    session.releaseEngine()

    let relaunched = try await unlock()
    XCTAssertFalse(relaunched.messages(with: bob).contains { $0.id == message.id })
    relaunched.releaseEngine()
  }

  func testAPhoneWhoseIdentityMovedAwayStillShowsItsChats() async throws {
    let first = try await unlock()
    let expected = Phone(first)
    let journal = IdentityMoveSourceJournal(
      url: FileManager.default.temporaryDirectory
        .appendingPathComponent("move-\(UUID().uuidString).source"))
    let archive = try await first.prepareIdentityMoveArchive(transferID: UUID())
    try journal.prepare(
      archive: archive, digest: Data(repeating: 1, count: 32), identity: first.identity)
    first.releaseEngine()

    let frozen = try state.session()
    frozen.makeSourceMoveJournal = { journal }
    try await frozen.attachStore(try state.store(io: .live()))
    XCTAssertTrue(frozen.isIdentityMoveFrozen)
    XCTAssertNil(frozen.engine)
    assertSame(frozen, expected, "frozen")
    frozen.releaseEngine()
  }

  /// A message can change only once a relay has it.
  private func send(
    _ text: String, to contact: Pigeon.Contact, from session: SessionManager
  ) throws -> ChatMessage {
    session.send(text, to: contact)
    let id = try XCTUnwrap(session.messages(with: contact).last).id
    session.setDelivery(.sent, messageID: id, contactID: contact.id)
    XCTAssertTrue(session.persist())
    return try XCTUnwrap(session.messages(with: contact).last)
  }

  func testChangesAfterTheMoveSurviveARelaunch() async throws {
    let session = try await unlock()
    let bob = try XCTUnwrap(session.contacts.first { $0.id == state.bob })
    let sent = try send("first try", to: bob, from: session)
    XCTAssertEqual(sent.kept?.differs, false, "history holds what was sent")
    XCTAssertTrue(session.edit(sent, to: "second try", in: bob))
    let received = try XCTUnwrap(session.messages(with: bob).first { !$0.mine && !$0.system })
    session.toggleReaction("👍", for: received, in: bob)
    let gone = try send("gone", to: bob, from: session)
    XCTAssertTrue(session.deleteForEveryone(gone, in: bob))
    let expected = Phone(session)
    session.releaseEngine()

    let relaunched = try await unlock()
    assertSame(relaunched, expected, "relaunched")
    let messages = relaunched.messages(with: bob)
    XCTAssertEqual(messages.first { $0.id == sent.id }?.edits?.earlierVersions, ["first try"])
    XCTAssertEqual(messages.first { $0.id == received.id }?.personalReaction, "👍")
    XCTAssertEqual(messages.first { $0.id == gone.id }?.deletedForEveryone, true)
    relaunched.deleteConversation(with: bob)
    relaunched.releaseEngine()

    let cleared = try await unlock()
    XCTAssertTrue(cleared.messages(with: bob).isEmpty)
    cleared.releaseEngine()
  }
}
