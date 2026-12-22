import CryptoKit
import PigeonFFI
import XCTest

@testable import Pigeon

@MainActor
final class MessageActionsTests: XCTestCase {
  private let groupID = Data(repeating: 1, count: 32)
  private let bob = Data(repeating: 3, count: 32)
  private let messageID = "00112233445566778899aabbccddeeff"

  func testDeletedReceivedMessageStaysDeletedAfterRelaunch() async throws {
    let bus = TestBus()
    let (keyA, keyB) = (SymmetricKey(size: .bits256), SymmetricKey(size: .bits256))
    let seedB = randomSeed()
    wipeStoreFamily(keyA, "actions-a.store")
    wipeStoreFamily(keyB, "actions-b.store")
    let alice = try await launchSession(
      seed: randomSeed(), key: keyA, file: "actions-a.store", bus: bus)
    let bob = try await launchSession(seed: seedB, key: keyB, file: "actions-b.store", bus: bus)
    bob.addContact(try contactCard(alice), admission: .verifiedInPerson)
    await bus.settle()
    alice.addContact(try contactCard(bob), admission: .verifiedInPerson)
    await bus.settle()
    let bobOnAlice = try XCTUnwrap(alice.contacts.first { $0.id == bob.memberID })
    alice.send("keep", to: bobOnAlice)
    await bus.settle()
    alice.send("delete me", to: bobOnAlice)
    await bus.settle()
    let aliceOnBob = try XCTUnwrap(bob.contacts.first { $0.id == alice.memberID })
    let doomed = try XCTUnwrap(bob.messages(with: aliceOnBob).first { $0.text == "delete me" })

    bob.deleteForMe(doomed, in: aliceOnBob)

    XCTAssertEqual(bob.messages(with: aliceOnBob).filter { !$0.system }.map(\.text), ["keep"])
    bus.disconnect(bob)
    let relaunched = try await launchSession(
      seed: seedB, key: keyB, file: "actions-b.store", bus: bus)
    XCTAssertEqual(
      relaunched.messages(with: aliceOnBob).filter { !$0.system }.map(\.text), ["keep"])
    XCTAssertTrue(
      alice.messages(with: bobOnAlice).contains { $0.text == "delete me" },
      "the sender keeps their copy")
  }

  func testAMessageStillSendingCannotBeDeleted() async throws {
    let session = try await launchSession(
      seed: randomSeed(), key: SymmetricKey(size: .bits256),
      file: "actions-pending-\(UUID().uuidString).store", bus: TestBus())

    XCTAssertFalse(session.canDeleteForMe(ChatMessage(mine: true, text: "x", pending: true)))
    XCTAssertTrue(session.canDeleteForMe(ChatMessage(mine: false, text: "x")))
  }

  func testDeletedGroupMessageKeepsATombstoneThatLaterReactionsStillFind() async throws {
    var conversation = GroupConversation(id: groupID)
    GroupEventReducer.reduce(message(), into: &conversation, localMember: bob)
    let session = try await launchSession(
      seed: randomSeed(), key: SymmetricKey(size: .bits256),
      file: "actions-group-\(UUID().uuidString).store", bus: TestBus())
    session.groupConversations[groupID] = conversation

    session.deleteGroupMessageForMe(messageID, in: groupID)

    var stored = try XCTUnwrap(session.groupConversations[groupID])
    XCTAssertEqual(stored.messages.first?.content, .deleted)
    XCTAssertNil(session.groupQuote(messageID, in: groupID), "a deleted message is not quoted")
    GroupEventReducer.reduce(reaction(), into: &stored, localMember: bob)
    XCTAssertEqual(stored.messages.first?.reactions.count, 1)
    XCTAssertEqual(stored.messages.first?.content, .deleted)
  }

  func testGroupQuoteIsOneShortLine() async throws {
    var conversation = GroupConversation(id: groupID)
    let long = "line one\n" + String(repeating: "x", count: 120)
    GroupEventReducer.reduce(message(long), into: &conversation, localMember: bob)
    let session = try await launchSession(
      seed: randomSeed(), key: SymmetricKey(size: .bits256),
      file: "actions-quote-\(UUID().uuidString).store", bus: TestBus())
    session.groupConversations[groupID] = conversation

    let quote = try XCTUnwrap(session.groupQuote(messageID, in: groupID))

    XCTAssertFalse(quote.contains("\n"))
    XCTAssertEqual(quote.count, 81)
  }

  private func message(_ text: String = "hello") -> GroupChatEvent {
    .message(.text(text, id: messageID, from: Data(repeating: 2, count: 32)))
  }

  private func reaction() -> GroupChatEvent {
    .reaction(messageID: messageID, emoji: "👍", by: Data(repeating: 2, count: 32))
  }
}
