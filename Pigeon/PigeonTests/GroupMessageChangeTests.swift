import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

final class GroupMessageChangeTests: XCTestCase {
  private let groupID = Data(repeating: 1, count: 32)
  private let alice = Data(repeating: 2, count: 32)
  private let bob = Data(repeating: 3, count: 32)
  private let carol = Data(repeating: 4, count: 32)
  private let originalID = "00112233445566778899aabbccddeeff"
  private let received = Date(timeIntervalSince1970: 1_800_000_000)

  func testTheSenderCanEditWithinFifteenMinutesAndEarlierVersionsAreKept() throws {
    var conversation = try conversationWithBobsMessage("first")

    try reduce(edit("second", by: bob), into: &conversation, at: received.addingTimeInterval(60))
    try reduce(edit("third", by: bob), into: &conversation, at: received.addingTimeInterval(900))

    let entry = try XCTUnwrap(conversation.messages.first)
    XCTAssertEqual(entry.content, .message("third", replyToMessageID: nil))
    XCTAssertEqual(entry.edits?.earlierVersions, ["first", "second"])
  }

  func testAnEditThatKeepsTheLinkKeepsItsPreview() throws {
    var conversation = try conversationWithBobsMessage("see https://www.apple.com")
    conversation.messages[0].linkPreview = PigeonLinkPreview(
      url: "https://www.apple.com", title: "Pigeon", siteName: "Pigeon",
      description: "Private messages", imageAttachmentIndex: nil)

    try reduce(
      edit("see https://www.apple.com today", by: bob), into: &conversation,
      at: received.addingTimeInterval(60))
    XCTAssertEqual(conversation.messages.first?.linkPreview?.url, "https://www.apple.com")

    try reduce(
      edit("never mind", by: bob), into: &conversation, at: received.addingTimeInterval(120))
    XCTAssertNil(conversation.messages.first?.linkPreview)
  }

  func testAnEditAfterTheWindowIsRefused() throws {
    var conversation = try conversationWithBobsMessage("first")

    try reduce(edit("late", by: bob), into: &conversation, at: received.addingTimeInterval(901))

    XCTAssertEqual(conversation.messages.first?.content, .message("first", replyToMessageID: nil))
    XCTAssertNil(conversation.messages.first?.edits)
  }

  func testAnEditOrDeleteFromAnotherMemberIsRefused() throws {
    var conversation = try conversationWithBobsMessage("first")

    try reduce(edit("forged", by: carol), into: &conversation, at: received)
    try reduce(deletion(by: carol), into: &conversation, at: received)

    XCTAssertEqual(conversation.messages.first?.content, .message("first", replyToMessageID: nil))
  }

  func testNamingTheOriginalSenderInThePayloadDoesNotMakeAChangeTheirs() throws {
    var conversation = try conversationWithBobsMessage("first")
    var spoof = Data("from: ".utf8)
    spoof.append(bob)

    try reduce(
      PigeonCoreEvent(
        id: "spoofed-edit",
        body: .groupMessageEdited(
          PigeonGroupMessageEditedEvent(
            groupID: groupID, messageID: freshMessageID(), senderIdentity: carol,
            targetMessageID: originalID, body: spoof, epoch: 1))),
      into: &conversation, at: received)

    XCTAssertEqual(conversation.messages.first?.content, .message("first", replyToMessageID: nil))
    XCTAssertNil(conversation.messages.first?.edits)
  }

  func testAnEditForAMessageThisDeviceDoesNotHoldIsIgnored() throws {
    var conversation = GroupConversation(id: groupID)

    XCTAssertNoThrow(try reduce(edit("x", by: bob), into: &conversation, at: received))
    XCTAssertTrue(conversation.messages.isEmpty)
  }

  func testDeviceKeepsAtMostTwentyEarlierVersions() throws {
    var conversation = try conversationWithBobsMessage("v0")

    for version in 1...25 {
      try reduce(edit("v\(version)", by: bob), into: &conversation, at: received)
    }

    let versions = try XCTUnwrap(conversation.messages.first?.edits?.earlierVersions)
    XCTAssertEqual(MessageEditHistory.maximumEarlierVersions, 20)
    XCTAssertEqual(versions, (5...24).map { "v\($0)" })
  }

  func testDeleteForEveryoneDropsTextVersionsAndReactionsAndIgnoresLaterReactions() throws {
    var conversation = try conversationWithBobsMessage("first")
    try reduce(edit("second", by: bob), into: &conversation, at: received)
    try reduce(reaction("👍", by: carol), into: &conversation, at: received)

    try reduce(deletion(by: bob), into: &conversation, at: received.addingTimeInterval(86_400))
    try reduce(reaction("❤️", by: alice), into: &conversation, at: received)
    try reduce(edit("revived", by: bob), into: &conversation, at: received)

    let entry = try XCTUnwrap(conversation.messages.first)
    XCTAssertEqual(entry.content, .deletedForEveryone)
    XCTAssertNil(entry.edits)
    XCTAssertTrue(entry.reactions.isEmpty)
  }

  func testDeleteForEveryoneDropsTheMessagesAttachments() throws {
    var conversation = try conversationWithBobsMessage("look")
    conversation.messages[0].attachments = [
      MessageAttachment(
        id: "photo", mediaType: "image/jpeg", fileName: nil, size: 1, width: 1, height: 1,
        durationMilliseconds: 0, thumbnail: Data(), pointer: nil, state: .stored)
    ]
    var direct = ChatMessage(mine: false, text: "look")
    direct.attachments = conversation.messages[0].attachments

    try reduce(deletion(by: bob), into: &conversation, at: received)
    direct.applyDeletionForEveryone()

    XCTAssertTrue(try XCTUnwrap(conversation.messages.first).attachments.isEmpty)
    XCTAssertTrue(direct.attachments.isEmpty)
  }

  func testADeleteAfterTwentyFourHoursIsRefused() throws {
    var conversation = try conversationWithBobsMessage("first")

    try reduce(deletion(by: bob), into: &conversation, at: received.addingTimeInterval(86_401))

    XCTAssertEqual(conversation.messages.first?.content, .message("first", replyToMessageID: nil))
  }

  func testReadByCountsDistinctReadersOnThisDevicesMessages() throws {
    var conversation = try conversation(withMessageFrom: alice, text: "mine")

    try reduce(read(by: bob), into: &conversation, at: received)
    try reduce(read(by: bob), into: &conversation, at: received)
    try reduce(read(by: carol), into: &conversation, at: received)

    XCTAssertEqual(conversation.messages.first?.readers, [bob, carol])
  }

  func testReadReceiptsAreDroppedWhenTheChatHasThemOff() throws {
    var conversation = try conversation(withMessageFrom: alice, text: "mine")

    try reduce(read(by: bob), into: &conversation, at: received, showsReadReceipts: false)

    XCTAssertEqual(conversation.messages.first?.readers, [])
  }

  func testTypingNeverReachesHistory() throws {
    var conversation = try conversationWithBobsMessage("first")
    let before = conversation

    try reduce(
      PigeonCoreEvent(
        id: "typing",
        body: .groupTypingChanged(
          PigeonGroupTypingChangedEvent(groupID: groupID, senderIdentity: bob, typing: true))),
      into: &conversation, at: received)

    XCTAssertEqual(conversation, before)
  }

  func testOwnMessagesCanBeEditedOnlyInsideTheWindow() throws {
    let conversation = try conversation(withMessageFrom: alice, text: "mine")

    XCTAssertTrue(
      conversation.allows(.edit(emptyText: false), to: originalID, by: alice, at: received))
    XCTAssertFalse(
      conversation.allows(
        .edit(emptyText: false), to: originalID, by: alice, at: received.addingTimeInterval(901)))
    XCTAssertTrue(
      conversation.allows(.delete, to: originalID, by: alice, at: received.addingTimeInterval(901)))
    XCTAssertFalse(conversation.allows(.delete, to: originalID, by: bob, at: received))
  }

  func testStoredEntriesFromBeforeMessageChangesStillDecode() throws {
    var current = try XCTUnwrap(conversationWithBobsMessage("hi").messages.first)
    current.readers = [carol]
    var fields = try XCTUnwrap(
      JSONSerialization.jsonObject(with: JSONEncoder().encode(current)) as? [String: Any])
    XCTAssertNotNil(fields.removeValue(forKey: "readers"))
    let legacy = try JSONSerialization.data(withJSONObject: fields)

    let entry = try JSONDecoder().decode(GroupChatEntry.self, from: legacy)

    XCTAssertEqual(entry.content, .message("hi", replyToMessageID: nil))
    XCTAssertNil(entry.edits)
    XCTAssertEqual(entry.readers, [])
  }

  private func conversationWithBobsMessage(_ text: String) throws -> GroupConversation {
    try conversation(withMessageFrom: bob, text: text)
  }

  private func conversation(withMessageFrom sender: Data, text: String) throws
    -> GroupConversation
  {
    var conversation = GroupConversation(id: groupID)
    try reduce(
      PigeonCoreEvent(
        id: "message",
        body: .groupMessageReceived(
          PigeonGroupMessageReceivedEvent(
            groupID: groupID, messageID: originalID, senderIdentity: sender,
            body: Data(text.utf8), replyToMessageID: nil, epoch: 1))),
      into: &conversation, at: received)
    conversation.messages[0].date = received
    return conversation
  }

  private func reduce(
    _ event: PigeonCoreEvent, into conversation: inout GroupConversation, at now: Date,
    showsReadReceipts: Bool = true
  ) throws {
    try GroupEventReducer.reduce(
      event, into: &conversation,
      context: GroupReductionContext(
        localIdentity: alice, now: now, showsReadReceipts: showsReadReceipts))
  }

  private func edit(_ text: String, by sender: Data) -> PigeonCoreEvent {
    PigeonCoreEvent(
      id: UUID().uuidString,
      body: .groupMessageEdited(
        PigeonGroupMessageEditedEvent(
          groupID: groupID, messageID: freshMessageID(), senderIdentity: sender,
          targetMessageID: originalID, body: Data(text.utf8), epoch: 1)))
  }

  private func deletion(by sender: Data) -> PigeonCoreEvent {
    PigeonCoreEvent(
      id: UUID().uuidString,
      body: .groupMessageDeleted(
        PigeonGroupMessageDeletedEvent(
          groupID: groupID, messageID: freshMessageID(), senderIdentity: sender,
          targetMessageID: originalID, epoch: 1)))
  }

  private func reaction(_ emoji: String, by sender: Data) -> PigeonCoreEvent {
    PigeonCoreEvent(
      id: UUID().uuidString,
      body: .groupReactionReceived(
        PigeonGroupReactionReceivedEvent(
          groupID: groupID, messageID: freshMessageID(), senderIdentity: sender,
          targetMessageID: originalID, reaction: emoji, epoch: 1)))
  }

  private func read(by reader: Data) -> PigeonCoreEvent {
    PigeonCoreEvent(
      id: UUID().uuidString,
      body: .groupMessagesRead(
        PigeonGroupMessagesReadEvent(
          groupID: groupID, readerIdentity: reader, messageIDs: [originalID], epoch: 1)))
  }

  private func freshMessageID() -> String {
    UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased()
  }
}
