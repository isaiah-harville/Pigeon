import CryptoKit
import XCTest

@testable import Pigeon

@MainActor
final class BlockedGroupMemberTests: XCTestCase {
  private let groupID = Data(repeating: 7, count: 32)

  private func launch(_ name: String) async throws -> (
    bob: SessionManager, mallory: Data, carol: Data
  ) {
    let bus = TestBus()
    var sessions: [SessionManager] = []
    for suffix in ["bob", "mallory", "carol"] {
      let key = SymmetricKey(size: .bits256)
      wipeStoreFamily(key, "\(name)-\(suffix).store")
      sessions.append(
        try await launchSession(
          seed: randomSeed(), key: key, file: "\(name)-\(suffix).store", bus: bus))
    }
    return (sessions[0], sessions[1].myID, sessions[2].myID)
  }

  private func message(_ id: String, from sender: Data, _ text: String, replyTo: String? = nil)
    -> GroupChatEntry
  {
    GroupChatEntry(
      id: id, sender: sender, mine: false,
      content: .message(text, replyToMessageID: replyTo))
  }

  func testABlockedMembersGroupMessagesAreCollapsedUncountedAndUnquoted() async throws {
    let (bob, mallory, carol) = try await launch("blocked-group-member")
    var conversation = GroupConversation(id: groupID)
    var fromMallory = message("m1", from: mallory, "buy my crypto")
    fromMallory.reactions = [mallory: "🔥", carol: "👍"]
    conversation.messages = [fromMallory, message("c1", from: carol, "hi", replyTo: "m1")]
    bob.groupConversations[groupID] = conversation
    XCTAssertEqual(bob.unreadCount(.group(groupID)), 2)

    bob.blockGroupMember(mallory)

    XCTAssertTrue(bob.isFromBlockedMember(fromMallory))
    XCTAssertFalse(bob.isFromBlockedMember(conversation.messages[1]))
    XCTAssertEqual(bob.unreadCount(.group(groupID)), 1, "a blocked member's message is not unread")
    XCTAssertEqual(bob.groupQuote("m1", in: groupID), "Message from a blocked person")
    XCTAssertEqual(
      bob.groupMessageText(fromMallory, text: "buy my crypto"), "Message from a blocked person")
    XCTAssertEqual(bob.reactionsFromUnblockedMembers(fromMallory.reactions), [carol: "👍"])

    bob.unblockContact(id: mallory)

    XCTAssertFalse(bob.isFromBlockedMember(fromMallory), "unblocking shows them again")
    XCTAssertEqual(bob.groupQuote("m1", in: groupID), "buy my crypto")
    XCTAssertEqual(bob.unreadCount(.group(groupID)), 2)
  }

  func testABlockedMembersPhotosAreLeftOutOfThePhotosViewerUntilUnblocked() async throws {
    let (bob, mallory, carol) = try await launch("blocked-group-member-photos")
    var fromMallory = message("m1", from: mallory, "")
    fromMallory.attachments = [photo("mallory-photo")]
    var fromCarol = message("c1", from: carol, "")
    fromCarol.attachments = [photo("carol-photo")]
    var conversation = GroupConversation(id: groupID)
    conversation.messages = [fromMallory, fromCarol]
    bob.groupConversations[groupID] = conversation
    XCTAssertEqual(bob.groupPhotos(in: groupID).map(\.id), ["carol-photo", "mallory-photo"])

    bob.blockGroupMember(mallory)

    XCTAssertEqual(bob.groupPhotos(in: groupID).map(\.id), ["carol-photo"])

    bob.unblockContact(id: mallory)

    XCTAssertEqual(bob.groupPhotos(in: groupID).map(\.id), ["carol-photo", "mallory-photo"])
  }

  func testAGroupReadReceiptLeavesOutABlockedMembersMessages() async throws {
    let (bob, mallory, carol) = try await launch("blocked-group-member-receipts")
    var conversation = GroupConversation(id: groupID)
    conversation.messages = [
      message("m1", from: mallory, "psst"), message("c1", from: carol, "hi"),
    ]
    bob.groupConversations[groupID] = conversation
    bob.blockGroupMember(mallory)

    bob.markDisplayed(.group(groupID))

    XCTAssertEqual(bob.groupReadReceipts[groupID]?.pending.map(\.messageID), ["c1"])
  }

  private func photo(_ id: String) -> MessageAttachment {
    MessageAttachment(
      id: id, mediaType: "image/jpeg", fileName: nil, size: 1, width: 1, height: 1,
      durationMilliseconds: 0, thumbnail: Data(), pointer: nil, state: .stored)
  }
}
