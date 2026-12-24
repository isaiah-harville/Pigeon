import Foundation
import XCTest

@testable import Pigeon

final class GroupEventReducerTests: XCTestCase {
  private let groupID = Data(repeating: 1, count: 32)
  private let alice = Data(repeating: 2, count: 48)
  private let bob = Data(repeating: 3, count: 48)
  private let messageID = "00112233445566778899aabbccddeeff"

  func testMemberAddedProducesStructuredStatusWithoutRemoteText() {
    var conversation = GroupConversation(id: groupID)

    reduce(.changed(.memberAdded(actor: alice, subject: bob)), into: &conversation)

    XCTAssertEqual(
      conversation.messages.last?.content,
      .status(.memberAdded(actor: alice, subject: bob)))
    XCTAssertEqual(conversation.messages.last?.sender, alice)
    XCTAssertEqual(conversation.messages.last?.mine, true)
  }

  func testMessageReactionAndDeliveryReduceByAuthenticatedIdentifiers() {
    var conversation = GroupConversation(id: groupID)
    let delivery = GroupDeliverySummary(state: .deliveredTo, deliveredCount: 1, intendedCount: 2)

    reduce(.message(message("hello", from: bob)), into: &conversation)
    reduce(.reaction(messageID: messageID, emoji: "👍", by: alice), into: &conversation)
    reduce(.delivery(messageID: messageID, delivery), into: &conversation)

    XCTAssertEqual(conversation.messages.first?.content, .message("hello", replyToMessageID: nil))
    XCTAssertEqual(conversation.messages.first?.reactions, [alice: "👍"])
    XCTAssertEqual(conversation.messages.first?.delivery, delivery)

    reduce(.reaction(messageID: messageID, emoji: nil, by: alice), into: &conversation)
    XCTAssertEqual(conversation.messages.first?.reactions, [:])
  }

  func testDuplicateEventIsIgnored() {
    var conversation = GroupConversation(id: groupID)

    reduce(.created(owner: alice), id: "created", into: &conversation)
    reduce(.created(owner: alice), id: "created", into: &conversation)

    XCTAssertEqual(conversation.messages.count, 1)
  }

  func testReactionAndDeliveryForAMessageNotInHistoryAreConsumedWithNoEffect() {
    let delivered = GroupDeliverySummary(state: .delivered, deliveredCount: 2, intendedCount: 2)
    for target in [messageID, messageID.uppercased(), "not-a-message-id"] {
      for event: GroupChatEvent in [
        .reaction(messageID: target, emoji: "👍", by: alice),
        .delivery(messageID: target, delivered),
      ] {
        var conversation = GroupConversation(id: groupID)

        reduce(event, id: "event", into: &conversation)

        XCTAssertEqual(conversation.messages, [])
      }
    }
  }

  private func message(_ text: String, from sender: Data) -> IncomingGroupMessage {
    .text(text, id: messageID, from: sender)
  }

  private func reduce(
    _ event: GroupChatEvent, id: String = UUID().uuidString,
    into conversation: inout GroupConversation
  ) {
    GroupEventReducer.reduce(event, id: id, into: &conversation, localMember: alice)
  }
}
