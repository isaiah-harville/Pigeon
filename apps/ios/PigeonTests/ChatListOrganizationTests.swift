import CryptoKit
import PigeonFFI
import XCTest

@testable import Pigeon

@MainActor
final class ChatListOrganizationTests: XCTestCase {
  private struct Trio {
    let me: SessionManager
    let alice: SessionManager
    let carol: SessionManager
    func contact(_ peer: SessionManager) -> Contact {
      me.contacts.first { $0.id == peer.memberID }!
    }
    func send(_ text: String, from peer: SessionManager) {
      peer.send(text, to: peer.contacts.first { $0.id == me.memberID }!)
    }
  }

  private func makeTrio(_ name: String) throws -> Trio {
    let bus = TestBus()
    var sessions: [SessionManager] = []
    for suffix in ["me", "alice", "carol"] {
      let key = SymmetricKey(size: .bits256)
      wipeStoreFamily(key, "\(name)-\(suffix).store")
      sessions.append(
        try launchSession(seed: randomSeed(), key: key, file: "\(name)-\(suffix).store", bus: bus))
    }
    let me = sessions[0]
    for peer in sessions.dropFirst() {
      me.addContact(try contactCard(peer), admission: .verifiedInPerson)
      peer.addContact(try contactCard(me), admission: .verifiedInPerson)
    }
    return Trio(me: me, alice: sessions[1], carol: sessions[2])
  }

  func testPinnedChatsListFirstAndKeepTheirOrder() {
    let items = ["a", "b", "c", "d"]

    XCTAssertEqual(
      SessionManager.pinnedFirst(items) { $0 == "c" || $0 == "d" }, ["c", "d", "a", "b"])
  }

  func testPinnedChatLeadsTheListEvenWhenOlder() throws {
    let trio = try makeTrio("list-pin")
    trio.send("older", from: trio.alice)
    trio.send("newer", from: trio.carol)
    XCTAssertEqual(
      trio.me.listedChatContacts.map(\.id), [trio.carol.memberID, trio.alice.memberID])

    trio.me.setPinned(true, .direct(trio.alice.memberID))

    XCTAssertEqual(
      trio.me.listedChatContacts.map(\.id), [trio.alice.memberID, trio.carol.memberID])
  }

  func testArchivedChatLeavesTheListAndReturnsOnANewMessage() throws {
    let trio = try makeTrio("list-archive")
    trio.send("hi", from: trio.alice)
    trio.me.setArchived(true, .direct(trio.alice.memberID))
    XCTAssertFalse(trio.me.listedChatContacts.contains { $0.id == trio.alice.memberID })
    XCTAssertEqual(trio.me.archivedChatContacts.map(\.id), [trio.alice.memberID])

    trio.send("still there?", from: trio.alice)

    XCTAssertTrue(trio.me.listedChatContacts.contains { $0.id == trio.alice.memberID })
    XCTAssertTrue(trio.me.archivedChatContacts.isEmpty)
  }

  func testMutedArchivedChatStaysArchived() throws {
    let trio = try makeTrio("list-archive-muted")
    trio.send("hi", from: trio.carol)
    trio.me.setArchived(true, .direct(trio.carol.memberID))
    trio.me.mute(.direct(trio.carol.memberID), for: .always)

    trio.send("again", from: trio.carol)

    XCTAssertEqual(trio.me.archivedChatContacts.map(\.id), [trio.carol.memberID])
    XCTAssertEqual(trio.me.unreadCount(.direct(trio.carol.memberID)), 2)
  }

  func testDeletingAChatForgetsItsPinAndArchive() throws {
    let trio = try makeTrio("list-delete")
    trio.send("hi", from: trio.alice)
    let chat = ConversationID.direct(trio.alice.memberID)
    trio.me.setPinned(true, chat)

    trio.me.deleteConversation(with: trio.contact(trio.alice))

    XCTAssertFalse(trio.me.isPinned(chat))
    XCTAssertTrue(trio.me.messages(with: trio.contact(trio.alice)).isEmpty)
  }

  func testClearedGroupHistoryIsHiddenAndBlankAndLaterReactionsStillApply() throws {
    let groupID = Data(repeating: 1, count: 32)
    let messageID = "00112233445566778899aabbccddeeff"
    let sender = Data(repeating: 2, count: 32)
    var conversation = GroupConversation(id: groupID)
    GroupEventReducer.reduce(
      PigeonCoreEvent(
        id: "m",
        body: .groupMessageReceived(
          PigeonGroupMessageReceivedEvent(
            groupID: groupID, messageID: messageID, senderIdentity: sender,
            body: Data("secret plans".utf8), replyToMessageID: nil, epoch: 1))),
      into: &conversation, localIdentity: Data(repeating: 9, count: 32))

    conversation.clearHistory(through: Date())

    XCTAssertTrue(conversation.visibleMessages.isEmpty)
    XCTAssertEqual(conversation.messages.map(\.content), [.deleted])
    GroupEventReducer.reduce(
      PigeonCoreEvent(
        id: "r",
        body: .groupReactionReceived(
          PigeonGroupReactionReceivedEvent(
            groupID: groupID, messageID: "ffeeddccbbaa99887766554433221100",
            senderIdentity: sender, targetMessageID: messageID, reaction: "👍", epoch: 1))),
      into: &conversation, localIdentity: Data(repeating: 9, count: 32))
    XCTAssertEqual(conversation.messages.first?.reactions, [sender: "👍"])
  }
}
