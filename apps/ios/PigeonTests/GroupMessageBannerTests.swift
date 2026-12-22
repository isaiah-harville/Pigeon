import CryptoKit
import XCTest

@testable import Pigeon

@MainActor
final class GroupMessageBannerTests: XCTestCase {
  func testAGroupMessageWithOnlyAPhotoNamesThePhotoInTheBanner() throws {
    let key = SymmetricKey(size: .bits256)
    wipeStoreFamily(key, "group-banner.store")
    let bob = try launchSession(
      seed: randomSeed(), key: key, file: "group-banner.store", bus: TestBus())
    let groupID = Data(repeating: 7, count: 32)
    let carol = Data(repeating: 3, count: 32)
    var entry = GroupChatEntry(
      id: "c1", senderIdentity: carol, mine: false,
      content: .message("", replyToMessageID: nil), epoch: 1)
    entry.attachments = [
      MessageAttachment(
        id: "photo", mediaType: "image/jpeg", fileName: nil, size: 1, width: 1, height: 1,
        durationMilliseconds: 0, thumbnail: Data(), pointer: nil, state: .stored)
    ]
    var conversation = GroupConversation(id: groupID)
    conversation.messages = [entry]
    bob.groupConversations[groupID] = conversation

    bob.announceGroupMessage("c1", in: groupID)

    XCTAssertEqual(bob.presenter.banner?.body, "\(bob.groupMemberName(carol)): Photo")
  }
}
