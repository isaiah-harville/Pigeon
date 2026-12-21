import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

final class GroupEventReducerTests: XCTestCase {
  private let groupID = Data(repeating: 1, count: 32)
  private let alice = Data(repeating: 2, count: 32)
  private let bob = Data(repeating: 3, count: 32)

  func testMemberAddedProducesStructuredStatusWithoutRemoteText() {
    var conversation = GroupConversation(id: groupID)
    let event = PigeonCoreEvent(
      id: "policy-1",
      body: .groupPolicyChanged(
        PigeonGroupPolicyChangedEvent(
          kind: .memberAdded,
          groupID: groupID,
          actorIdentity: alice,
          subjectIdentity: bob,
          epoch: 4,
          policyRevision: 2,
          name: "Birds",
          meshEnabled: false,
          relayURL: "https://relay.example")))

    GroupEventReducer.reduce(event, into: &conversation, localIdentity: alice)

    XCTAssertEqual(
      conversation.messages.last?.content,
      .status(.memberAdded(actor: alice, subject: bob)))
  }

  func testMessageReactionAndDeliveryReduceByAuthenticatedIdentifiers() {
    var conversation = GroupConversation(id: groupID)
    let messageID = "00112233445566778899aabbccddeeff"
    let message = PigeonCoreEvent(
      id: "message-event",
      body: .groupMessageReceived(
        PigeonGroupMessageReceivedEvent(
          groupID: groupID,
          messageID: messageID,
          senderIdentity: bob,
          body: Data("hello".utf8),
          replyToMessageID: nil,
          epoch: 3)))
    let reaction = PigeonCoreEvent(
      id: "reaction-event",
      body: .groupReactionReceived(
        PigeonGroupReactionReceivedEvent(
          groupID: groupID,
          messageID: "ffeeddccbbaa99887766554433221100",
          senderIdentity: alice,
          targetMessageID: messageID,
          reaction: "👍",
          epoch: 3)))
    let delivery = PigeonCoreEvent(
      id: "delivery-event",
      body: .groupDeliveryChanged(
        PigeonGroupDeliveryChangedEvent(
          groupID: groupID,
          messageID: messageID,
          state: .deliveredTo,
          epoch: 3,
          deliveredCount: 1,
          intendedCount: 2)))

    GroupEventReducer.reduce(message, into: &conversation, localIdentity: alice)
    GroupEventReducer.reduce(reaction, into: &conversation, localIdentity: alice)
    GroupEventReducer.reduce(delivery, into: &conversation, localIdentity: alice)

    XCTAssertEqual(conversation.messages.first?.content, .message("hello", replyToMessageID: nil))
    XCTAssertEqual(conversation.messages.first?.reactions, [alice: "👍"])
    XCTAssertEqual(
      conversation.messages.first?.delivery,
      GroupDeliverySummary(state: .deliveredTo, deliveredCount: 1, intendedCount: 2))
  }

  func testDuplicateEventIsIgnored() {
    var conversation = GroupConversation(id: groupID)
    let event = PigeonCoreEvent(
      id: "created",
      body: .groupCreated(
        PigeonGroupCreatedEvent(
          groupID: groupID,
          ownerIdentity: alice,
          name: "Birds",
          relayURL: "https://relay.example",
          meshEnabled: false,
          epoch: 1,
          policyRevision: 1)))

    GroupEventReducer.reduce(event, into: &conversation, localIdentity: alice)
    GroupEventReducer.reduce(event, into: &conversation, localIdentity: alice)

    XCTAssertEqual(conversation.messages.count, 1)
  }

  func testReactionAndDeliveryForAMessageNotInHistoryAreConsumedWithNoEffect() {
    let absent = "00112233445566778899aabbccddeeff"
    for target in [absent, absent.uppercased(), "not-a-message-id"] {
      assertConsumedWithNoEffect(
        .groupReactionReceived(
          PigeonGroupReactionReceivedEvent(
            groupID: groupID, messageID: "ffeeddccbbaa99887766554433221100",
            senderIdentity: alice, targetMessageID: target, reaction: "👍", epoch: 3)))
      assertConsumedWithNoEffect(
        .groupDeliveryChanged(
          PigeonGroupDeliveryChangedEvent(
            groupID: groupID, messageID: target, state: .delivered, epoch: 3,
            deliveredCount: 2, intendedCount: 2)))
    }
  }

  func testAPolicyChangeOfAnUnknownKindIsConsumedWithNoEffect() {
    assertConsumedWithNoEffect(
      .groupPolicyChanged(
        PigeonGroupPolicyChangedEvent(
          kind: .unknown(99), groupID: groupID, actorIdentity: alice, subjectIdentity: bob,
          epoch: 4, policyRevision: 2, name: "Birds", meshEnabled: false,
          relayURL: "https://relay.example")))
  }

  func testAMessageThatIsNotUTF8IsShownWithReplacementCharacters() {
    var conversation = GroupConversation(id: groupID)
    let event = PigeonCoreEvent(
      id: "message-event",
      body: .groupMessageReceived(
        PigeonGroupMessageReceivedEvent(
          groupID: groupID, messageID: "00112233445566778899aabbccddeeff",
          senderIdentity: bob, body: Data([0x68, 0x69, 0xFF]), replyToMessageID: nil, epoch: 3)))

    GroupEventReducer.reduce(event, into: &conversation, localIdentity: alice)

    XCTAssertEqual(
      conversation.messages.map(\.content), [.message("hi\u{FFFD}", replyToMessageID: nil)])
  }

  private func assertConsumedWithNoEffect(
    _ body: PigeonCoreEvent.Body, file: StaticString = #filePath, line: UInt = #line
  ) {
    var conversation = GroupConversation(id: groupID)

    GroupEventReducer.reduce(
      PigeonCoreEvent(id: "event", body: body), into: &conversation, localIdentity: alice)

    XCTAssertEqual(conversation.messages, [], file: file, line: line)
    XCTAssertTrue(conversation.hasProcessed("event"), file: file, line: line)
  }
}
