import Foundation
import XCTest

@testable import PigeonFFI

final class PigeonGroupMessageEventTests: XCTestCase {
  private let groupID = Data(repeating: 7, count: 32)
  private let sender = Data([9])
  private let target = "00112233445566778899aabbccddeeff"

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
      try PigeonCoreEvent(proto: event)?.body,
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
      try PigeonCoreEvent(proto: event)?.body,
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
      try PigeonCoreEvent(proto: event)?.body,
      .groupMessagesRead(
        PigeonGroupMessagesReadEvent(
          groupID: groupID, readerIdentity: sender, messageIDs: [target], epoch: 4)))

    var typing = Pigeon_Wire_V1_GroupTypingChanged()
    typing.groupID = groupID
    typing.senderIdentity = sender
    typing.typing = true
    event.groupTypingChanged = typing
    XCTAssertEqual(
      try PigeonCoreEvent(proto: event)?.body,
      .groupTypingChanged(
        PigeonGroupTypingChangedEvent(groupID: groupID, senderIdentity: sender, typing: true)))
  }
}
