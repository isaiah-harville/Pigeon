import CryptoKit
import Foundation
import XCTest

@testable import Pigeon

@MainActor
final class GroupPersistenceTests: XCTestCase {
  func testGroupConversationHistorySurvivesSaveAndReload() throws {
    let store = freshStore()
    let persistence = SessionPersistence()
    let groupID = Data(repeating: 31, count: 32)
    var conversation = GroupConversation(id: groupID)
    conversation.messages.append(
      GroupChatEntry(
        id: UUID().uuidString,
        sender: Data(repeating: 32, count: 48),
        mine: true,
        content: .message("hello flock", replyToMessageID: nil)))
    conversation.markProcessed("event-1")

    _ = try persistence.attach(store)
    XCTAssertTrue(
      persistence.save(
        SessionPersistence.Snapshot(
          contacts: [],
          conversations: [:],
          groupConversations: [groupID: conversation],
          ephemeralContactIDs: [],
          myName: "Alice")))

    let reloaded = try persistence.attach(store)
    XCTAssertEqual(reloaded.groupConversations[groupID], conversation)
  }

  /// History written up to 2.5 names members by root key.
  func testHistoryThatNamesMembersByRootKeyLoadsWithMemberIDs() throws {
    let keys = try (1...2).map { _ in try MLDSA65.PrivateKey().publicKey.rawRepresentation }
    let ids = try keys.map { try XCTUnwrap(MemberID.of(rootKey: $0)) }
    let (alice, bob) = (keys[0], keys[1])
    let message: [String: Any] = [
      "id": "00112233445566778899aabbccddeeff", "senderIdentity": alice.base64EncodedString(),
      "mine": true, "content": ["message": ["_0": "hello"]], "epoch": 4, "date": 0,
      "reactions": [bob.base64EncodedString(), "👍"],
      "readers": [bob.base64EncodedString()], "attachments": [Any](),
    ]
    let status: [String: Any] = [
      "id": "event", "senderIdentity": alice.base64EncodedString(), "mine": true,
      "content": [
        "status": [
          "_0": [
            "memberAdded": [
              "actor": alice.base64EncodedString(), "subject": bob.base64EncodedString(),
            ]
          ]
        ]
      ], "epoch": 4, "date": 0, "reactions": [Any](), "readers": [Any](), "attachments": [Any](),
    ]
    let stored = try JSONSerialization.data(withJSONObject: [message, status])

    let entries = try JSONDecoder().decode([GroupChatEntry].self, from: stored)

    XCTAssertEqual(entries.map(\.sender), [ids[0], ids[0]])
    XCTAssertEqual(entries[0].reactions, [ids[1]: "👍"])
    XCTAssertEqual(entries[0].readers, [ids[1]])
    XCTAssertEqual(entries[1].content, .status(.memberAdded(actor: ids[0], subject: ids[1])))
    let again = try JSONDecoder().decode(
      [GroupChatEntry].self, from: JSONEncoder().encode(entries))
    XCTAssertEqual(again, entries)
  }
}
