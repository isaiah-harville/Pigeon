import Foundation
import PigeonClientSDK
import XCTest

@testable import PigeonFFI

final class PigeonMessageChangeTests: XCTestCase {
  private let groupID = Data(repeating: 3, count: 32)
  private let target = String(repeating: "ab", count: 16)
  private let sender = Data(repeating: 5, count: 32)

  func testGroupChangeCommandsEncodeTheirBodies() throws {
    let edit = try PigeonCoreCommand(
      id: "edit",
      body: .sendGroupEdit(
        PigeonSendGroupEdit(
          groupID: groupID, targetMessageID: target, body: Data("fixed".utf8),
          senderTimestampMilliseconds: 7))
    ).proto()
    XCTAssertEqual(edit.sendGroupEdit.groupID, groupID)
    XCTAssertEqual(edit.sendGroupEdit.targetMessageID, target)
    XCTAssertEqual(edit.sendGroupEdit.body, Data("fixed".utf8))
    XCTAssertEqual(edit.sendGroupEdit.senderTimestampMs, 7)

    let deletion = try PigeonCoreCommand(
      id: "delete",
      body: .sendGroupDeletion(
        PigeonSendGroupDeletion(
          groupID: groupID, targetMessageID: target, senderTimestampMilliseconds: 8))
    ).proto()
    XCTAssertEqual(deletion.sendGroupDeletion.targetMessageID, target)
    XCTAssertEqual(deletion.sendGroupDeletion.senderTimestampMs, 8)

    let read = try PigeonCoreCommand(
      id: "read",
      body: .sendGroupReadReceipts(
        PigeonSendGroupReadReceipts(
          groupID: groupID,
          messages: [PigeonGroupReadMessage(originalSenderIdentity: sender, messageID: target)]))
    ).proto()
    XCTAssertEqual(read.sendGroupReadReceipts.messages.map(\.originalSenderIdentity), [sender])
    XCTAssertEqual(read.sendGroupReadReceipts.messages.map(\.messageID), [target])

    let typing = try PigeonCoreCommand(
      id: "typing", body: .sendGroupTyping(groupID: groupID, typing: true)
    ).proto()
    XCTAssertEqual(typing.sendGroupTyping.groupID, groupID)
    XCTAssertTrue(typing.sendGroupTyping.typing)
  }

  func testGroupChangeEventsMapFromProtobuf() throws {
    var edited = Pigeon_Wire_V1_GroupMessageEdited()
    edited.groupID = groupID
    edited.messageID = "edit"
    edited.senderIdentity = sender
    edited.targetMessageID = target
    edited.body = Data("fixed".utf8)
    edited.epoch = 4
    var event = Pigeon_Wire_V1_AppEvent()
    event.groupMessageEdited = edited
    XCTAssertEqual(
      try PigeonCoreEvent(proto: event).body,
      .groupMessageEdited(
        PigeonGroupMessageEditedEvent(
          groupID: groupID, messageID: "edit", senderIdentity: sender, targetMessageID: target,
          body: Data("fixed".utf8), epoch: 4)))

    var deleted = Pigeon_Wire_V1_GroupMessageDeleted()
    deleted.groupID = groupID
    deleted.messageID = "delete"
    deleted.senderIdentity = sender
    deleted.targetMessageID = target
    deleted.epoch = 4
    event.groupMessageDeleted = deleted
    XCTAssertEqual(
      try PigeonCoreEvent(proto: event).body,
      .groupMessageDeleted(
        PigeonGroupMessageDeletedEvent(
          groupID: groupID, messageID: "delete", senderIdentity: sender, targetMessageID: target,
          epoch: 4)))

    var read = Pigeon_Wire_V1_GroupMessagesRead()
    read.groupID = groupID
    read.readerIdentity = sender
    read.messageIds = [target]
    read.epoch = 4
    event.groupMessagesRead = read
    XCTAssertEqual(
      try PigeonCoreEvent(proto: event).body,
      .groupMessagesRead(
        PigeonGroupMessagesReadEvent(
          groupID: groupID, readerIdentity: sender, messageIDs: [target], epoch: 4)))

    var typing = Pigeon_Wire_V1_GroupTypingChanged()
    typing.groupID = groupID
    typing.senderIdentity = sender
    typing.typing = true
    event.groupTypingChanged = typing
    XCTAssertEqual(
      try PigeonCoreEvent(proto: event).body,
      .groupTypingChanged(
        PigeonGroupTypingChangedEvent(groupID: groupID, senderIdentity: sender, typing: true)))
  }

  func testOutboundItemsCarryTheirDeliveryClass() {
    var item = Pigeon_Wire_V1_OutboundItem()
    item.itemID = "typing"
    item.kind = .groupMessage
    XCTAssertEqual(PigeonCoreOutboundItem(proto: item).delivery, .unspecified)
    item.delivery = .quiet
    XCTAssertEqual(PigeonCoreOutboundItem(proto: item).delivery, .quiet)
    item.delivery = .live
    XCTAssertEqual(PigeonCoreOutboundItem(proto: item).delivery, .live)
  }

  func testTheSharedRuleDecidesEditsAndDeletes() {
    let original = PigeonOriginalMessage(sender: sender, receivedAtMilliseconds: 1_000)
    let limits = messageChangeLimits()
    let editEnd = 1_000 + limits.editWindowMs
    XCTAssertEqual(
      pigeonCheckMessageChange(
        .edit(emptyText: false), to: original, by: sender, nowMilliseconds: editEnd),
      .allowed)
    XCTAssertEqual(
      pigeonCheckMessageChange(
        .edit(emptyText: false), to: original, by: sender, nowMilliseconds: editEnd + 1),
      .windowClosed)
    XCTAssertEqual(
      pigeonCheckMessageChange(
        .delete, to: original, by: sender, nowMilliseconds: editEnd + 1),
      .allowed)
    XCTAssertEqual(
      pigeonCheckMessageChange(
        .delete, to: original, by: Data(repeating: 6, count: 32), nowMilliseconds: 1_000),
      .notOriginalSender)
    XCTAssertEqual(
      pigeonCheckMessageChange(
        .edit(emptyText: true), to: original, by: sender, nowMilliseconds: 1_000),
      .emptyText)
    XCTAssertEqual(
      pigeonCheckMessageChange(
        .delete,
        to: PigeonOriginalMessage(sender: sender, receivedAtMilliseconds: 1_000, deleted: true),
        by: sender, nowMilliseconds: 1_000),
      .alreadyDeleted)
    XCTAssertEqual(limits.maxReadReceiptIds, 128)
  }
}
