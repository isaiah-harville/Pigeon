import CryptoKit
import PigeonFFI
import XCTest

@testable import Pigeon

/// Edits, deletes, read receipts, and typing between two 1:1 sessions on a
/// test bus.
@MainActor
final class DirectMessageChangeTests: XCTestCase {
  private var bus = TestBus()
  private var alice: SessionManager!
  private var bob: SessionManager!
  private var bobOnAlice: Contact!
  private var aliceOnBob: Contact!

  override func setUp() async throws {
    bus = TestBus()
    alice = try await launchSession(
      seed: randomSeed(), key: SymmetricKey(size: .bits256),
      file: "changes-a-\(UUID().uuidString).store", bus: bus)
    bob = try await launchSession(
      seed: randomSeed(), key: SymmetricKey(size: .bits256),
      file: "changes-b-\(UUID().uuidString).store", bus: bus)
    bob.addContact(try contactCard(alice), admission: .verifiedInPerson)
    await bus.settle()
    alice.addContact(try contactCard(bob), admission: .verifiedInPerson)
    await bus.settle()
    bobOnAlice = try XCTUnwrap(alice.contacts.first { $0.id == bob.memberID })
    aliceOnBob = try XCTUnwrap(bob.contacts.first { $0.id == alice.memberID })
  }

  func testAnEditReachesTheRecipientWithItsEarlierVersion() async throws {
    let sent = try await send("helo")
    await bus.settle()

    XCTAssertTrue(alice.canEdit(sent, in: bobOnAlice))
    XCTAssertTrue(alice.edit(sent, to: "hello", in: bobOnAlice))
    await bus.settle()

    let received = try received("hello")
    XCTAssertEqual(received.edits?.earlierVersions, ["helo"])
    XCTAssertEqual(try sentMessage(sent.id).text, "hello")
  }

  func testAContactCannotEditOrDeleteSomeoneElsesMessage() async throws {
    let sent = try await send("mine")
    await bus.settle()
    let copy = try received("mine")

    XCTAssertFalse(bob.canEdit(copy, in: aliceOnBob))
    XCTAssertFalse(bob.canDeleteForEveryone(copy, in: aliceOnBob))
    let engine = try XCTUnwrap(bob.engine)
    for text in ["forged", "from \(alice.memberID.hexEncoded)"] {
      _ = try engine.editText(
        memberId: alice.memberID.hexEncoded, messageId: sent.id.uuidString, text: text, id: nil)
    }
    _ = try engine.deleteForEveryone(
      memberId: alice.memberID.hexEncoded, messageId: sent.id.uuidString)
    await bus.settle()

    let kept = try sentMessage(sent.id)
    XCTAssertEqual(kept.text, "mine")
    XCTAssertNil(kept.edits)
    XCTAssertFalse(kept.deletedForEveryone)
  }

  func testDeleteForEveryoneBlanksBothCopiesAndLaterReactionsAreIgnored() async throws {
    let sent = try await send("oops")
    await bus.settle()
    let copy = try received("oops")
    bob.toggleReaction("👍", for: copy, in: aliceOnBob)
    await bus.settle()

    XCTAssertTrue(alice.deleteForEveryone(sent, in: bobOnAlice))
    await bus.settle()
    bob.toggleReaction("❤️", for: copy, in: aliceOnBob)
    await bus.settle()

    let deleted = try XCTUnwrap(bob.messages(with: aliceOnBob).first { $0.id == copy.id })
    XCTAssertTrue(deleted.deletedForEveryone)
    XCTAssertEqual(deleted.text, "")
    XCTAssertNil(deleted.personalReaction)
    XCTAssertTrue(try sentMessage(sent.id).deletedForEveryone)
    XCTAssertTrue(try sentMessage(sent.id).otherReactions.isEmpty)
    XCTAssertFalse(alice.canEdit(try sentMessage(sent.id), in: bobOnAlice))
  }

  func testEditsAreOfferedOnlyForFifteenMinutesAndDeletesForADay() async throws {
    var sent = try await send("old")
    await bus.settle()

    sent.date = Date().addingTimeInterval(-16 * 60)
    XCTAssertFalse(alice.canEdit(sent, in: bobOnAlice))
    XCTAssertTrue(alice.canDeleteForEveryone(sent, in: bobOnAlice))
    sent.date = Date().addingTimeInterval(-25 * 3_600)
    XCTAssertFalse(alice.canDeleteForEveryone(sent, in: bobOnAlice))
  }

  func testReadingAChatSendsOneReceiptAndTheSenderShowsRead() async throws {
    let sent = try await send("read me")
    await bus.settle()

    bob.openConversation(.direct(aliceOnBob.id))
    await bus.settle()

    try await waitUntil { (try? self.sentMessage(sent.id).readAt) != nil }
  }

  func testWithReadReceiptsOffTheReaderSendsNoneAndTheSenderShowsNone() async throws {
    bob.setReadReceipts(false, for: .direct(aliceOnBob.id))
    alice.setReadReceipts(false, for: .direct(bobOnAlice.id))
    let sent = try await send("private")
    await bus.settle()

    bob.openConversation(.direct(aliceOnBob.id))
    await bus.settle()
    try bob.engine?.markRead(
      memberId: alice.myID.hexEncoded, messageIds: [sent.id.uuidString])
    await bus.settle()
    try await Task.sleep(for: .milliseconds(300))

    XCTAssertNil(try sentMessage(sent.id).readAt)
  }

  func testTypingShowsOnlyWhileTheChatIsOnScreenAndStopsOnSend() async throws {
    let chat = ConversationID.direct(bobOnAlice.id)
    alice.draftChanged("h", in: chat)
    await bus.settle()
    XCTAssertEqual(bob.typers(in: .direct(aliceOnBob.id)), [], "a chat not on screen is silent")

    alice.openConversation(chat)
    await bus.settle()
    alice.draftChanged("hi", in: chat)
    await bus.settle()
    XCTAssertEqual(bob.typers(in: .direct(aliceOnBob.id)), [aliceOnBob.id])

    alice.send("hi", to: bobOnAlice)
    await bus.settle()
    XCTAssertEqual(bob.typers(in: .direct(aliceOnBob.id)), [])
    XCTAssertFalse(
      bob.messages(with: aliceOnBob).contains { $0.text.isEmpty && !$0.system },
      "typing never becomes history")
  }

  private func send(_ text: String) async throws -> ChatMessage {
    alice.send(text, to: bobOnAlice)
    await bus.settle()
    return try XCTUnwrap(alice.messages(with: bobOnAlice).last { $0.text == text })
  }

  private func received(_ text: String) throws -> ChatMessage {
    try XCTUnwrap(bob.messages(with: aliceOnBob).last { $0.text == text })
  }

  private func sentMessage(_ id: UUID) throws -> ChatMessage {
    try XCTUnwrap(alice.messages(with: bobOnAlice).first { $0.id == id })
  }

  private func waitUntil(_ condition: @escaping () -> Bool) async throws {
    for _ in 0..<50 where !condition() {
      await bus.settle()
      try await Task.sleep(for: .milliseconds(100))
    }
    XCTAssertTrue(condition())
  }
}
