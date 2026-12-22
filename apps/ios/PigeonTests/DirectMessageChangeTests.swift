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
    alice = try launchSession(
      seed: randomSeed(), key: SymmetricKey(size: .bits256),
      file: "changes-a-\(UUID().uuidString).store", bus: bus)
    bob = try launchSession(
      seed: randomSeed(), key: SymmetricKey(size: .bits256),
      file: "changes-b-\(UUID().uuidString).store", bus: bus)
    bob.addContact(try contactCard(alice), admission: .verifiedInPerson)
    alice.addContact(try contactCard(bob), admission: .verifiedInPerson)
    bobOnAlice = try XCTUnwrap(alice.contacts.first { $0.id == bob.memberID })
    aliceOnBob = try XCTUnwrap(bob.contacts.first { $0.id == alice.memberID })
  }

  func testAnEditReachesTheRecipientWithItsEarlierVersion() throws {
    let sent = try send("helo")

    XCTAssertTrue(alice.canEdit(sent, in: bobOnAlice))
    XCTAssertTrue(alice.edit(sent, to: "hello", in: bobOnAlice))

    let received = try received("hello")
    XCTAssertEqual(received.edits?.earlierVersions, ["helo"])
    XCTAssertEqual(try sentMessage(sent.id).text, "hello")
  }

  func testAContactCannotEditOrDeleteSomeoneElsesMessage() throws {
    let sent = try send("mine")
    let copy = try received("mine")

    XCTAssertFalse(bob.canEdit(copy, in: aliceOnBob))
    XCTAssertFalse(bob.canDeleteForEveryone(copy, in: aliceOnBob))
    try bob.sendDirectCoreApplication(
      .edit(messageID: sent.id.uuidString, text: "forged"), id: UUID(), to: aliceOnBob)
    try bob.sendDirectCoreApplication(
      .edit(
        messageID: sent.id.uuidString,
        text: "from \(alice.memberID.hexEncoded) \(alice.myID.base64EncodedString())"),
      id: UUID(), to: aliceOnBob)
    try bob.sendDirectCoreApplication(
      .deletion(messageID: sent.id.uuidString), id: UUID(), to: aliceOnBob)

    let kept = try sentMessage(sent.id)
    XCTAssertEqual(kept.text, "mine")
    XCTAssertNil(kept.edits)
    XCTAssertFalse(kept.deletedForEveryone)
  }

  func testDeleteForEveryoneBlanksBothCopiesAndLaterReactionsAreIgnored() throws {
    let sent = try send("oops")
    let copy = try received("oops")
    bob.toggleReaction("👍", for: copy, in: aliceOnBob)

    XCTAssertTrue(alice.deleteForEveryone(sent, in: bobOnAlice))
    bob.toggleReaction("❤️", for: copy, in: aliceOnBob)

    let deleted = try XCTUnwrap(bob.messages(with: aliceOnBob).first { $0.id == copy.id })
    XCTAssertTrue(deleted.deletedForEveryone)
    XCTAssertEqual(deleted.text, "")
    XCTAssertNil(deleted.personalReaction)
    XCTAssertTrue(try sentMessage(sent.id).deletedForEveryone)
    XCTAssertTrue(try sentMessage(sent.id).otherReactions.isEmpty)
    XCTAssertFalse(alice.canEdit(try sentMessage(sent.id), in: bobOnAlice))
  }

  func testEditsAreOfferedOnlyForFifteenMinutesAndDeletesForADay() throws {
    var sent = try send("old")

    sent.date = Date().addingTimeInterval(-16 * 60)
    XCTAssertFalse(alice.canEdit(sent, in: bobOnAlice))
    XCTAssertTrue(alice.canDeleteForEveryone(sent, in: bobOnAlice))
    sent.date = Date().addingTimeInterval(-25 * 3_600)
    XCTAssertFalse(alice.canDeleteForEveryone(sent, in: bobOnAlice))
  }

  func testReadingAChatSendsOneReceiptAndTheSenderShowsRead() async throws {
    let sent = try send("read me")

    bob.openConversation(.direct(aliceOnBob.id))

    try await waitUntil { (try? self.sentMessage(sent.id).readAt) != nil }
  }

  func testWithReadReceiptsOffTheReaderSendsNoneAndTheSenderShowsNone() async throws {
    bob.setReadReceipts(false, for: .direct(aliceOnBob.id))
    alice.setReadReceipts(false, for: .direct(bobOnAlice.id))
    let sent = try send("private")

    bob.openConversation(.direct(aliceOnBob.id))
    try bob.sendDirectCoreApplication(
      .readReceipt(messageIDs: [sent.id.uuidString]), id: UUID(), to: aliceOnBob)
    try await Task.sleep(for: .milliseconds(300))

    XCTAssertNil(try sentMessage(sent.id).readAt)
  }

  func testTypingShowsOnlyWhileTheChatIsOnScreenAndStopsOnSend() throws {
    let chat = ConversationID.direct(bobOnAlice.id)
    alice.draftChanged("h", in: chat)
    XCTAssertEqual(bob.typers(in: .direct(aliceOnBob.id)), [], "a chat not on screen is silent")

    alice.openConversation(chat)
    alice.draftChanged("hi", in: chat)
    XCTAssertEqual(bob.typers(in: .direct(aliceOnBob.id)), [aliceOnBob.id])

    alice.send("hi", to: bobOnAlice)
    XCTAssertEqual(bob.typers(in: .direct(aliceOnBob.id)), [])
    XCTAssertFalse(
      bob.messages(with: aliceOnBob).contains { $0.text.isEmpty && !$0.system },
      "typing never becomes history")
  }

  private func send(_ text: String) throws -> ChatMessage {
    alice.send(text, to: bobOnAlice)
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
      try await Task.sleep(for: .milliseconds(100))
    }
    XCTAssertTrue(condition())
  }
}
