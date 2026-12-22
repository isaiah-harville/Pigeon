import Foundation
import XCTest

@testable import Pigeon

final class ChatPhotosTests: XCTestCase {
  private let contactID = Data(repeating: 1, count: 48)

  private func attachment(_ id: String, _ mediaType: String) -> MessageAttachment {
    MessageAttachment(
      id: id, mediaType: mediaType, fileName: nil, size: 1, width: 1, height: 1,
      durationMilliseconds: 0, thumbnail: Data(), pointer: nil, state: .stored)
  }

  private func message(_ seconds: TimeInterval, _ attachments: [MessageAttachment])
    -> ChatMessage
  {
    var message = ChatMessage(mine: false, text: "")
    message.date = Date(timeIntervalSince1970: seconds)
    message.attachments = attachments
    return message
  }

  func testPhotosAndVideosAreNewestFirstAndFilesAreLeftOut() {
    let messages = [
      message(100, [attachment("old-a", "image/jpeg"), attachment("old-b", "video/mp4")]),
      message(300, [attachment("new", "image/png")]),
      message(200, [attachment("doc", "application/pdf"), attachment("mid", "image/heic")]),
    ]

    let photos = ChatPhotos.direct(messages, contactID: contactID)

    XCTAssertEqual(photos.map(\.id), ["new", "mid", "old-a", "old-b"])
    XCTAssertEqual(photos.first?.messageID, messages[1].id.uuidString)
  }

  func testMessagesSentAtTheSameTimeKeepTheLaterOneFirst() {
    let messages = [
      message(100, [attachment("first", "image/jpeg")]),
      message(100, [attachment("second", "image/jpeg")]),
    ]

    XCTAssertEqual(
      ChatPhotos.direct(messages, contactID: contactID).map(\.id), ["second", "first"])
  }

  func testGroupPhotosNameTheirEntryAndSender() {
    let sender = Data(repeating: 2, count: 32)
    var entry = GroupChatEntry(
      id: "entry", senderIdentity: sender, mine: false,
      content: .message("", replyToMessageID: nil), epoch: 1)
    entry.attachments = [attachment("photo", "image/jpeg")]
    let groupID = Data(repeating: 3, count: 32)

    let photos = ChatPhotos.group([entry], groupID: groupID)

    XCTAssertEqual(photos.map(\.messageID), ["entry"])
    XCTAssertEqual(photos.first?.senderIdentity, sender)
    XCTAssertEqual(photos.first?.location, .group(groupID: groupID, entryID: "entry"))
  }
}
