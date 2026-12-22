import Foundation
import PigeonClientSDK
import XCTest

@testable import Pigeon

extension SessionEngineTests {
  /// The relay in an attachment's pointer is the sender's claim, and the
  /// engine refuses one that is not this user's. The app then says it is gone.
  func testAnAttachmentTheEngineRefusesToFetchIsShownAsFailed() async throws {
    let fixture = try await makeFixture()
    let contact = try await addPeer("Bob", to: fixture)
    let attachment = MessageAttachment(
      received: Attachment(
        mediaType: "image/jpeg", fileName: nil, size: 3, width: 4, height: 3, durationMs: 0,
        thumbnail: Data(), pointer: Data("elsewhere".utf8)))
    var message = ChatMessage(mine: false, text: "")
    message.attachments = [attachment]
    XCTAssertTrue(fixture.manager.record(message, for: contact.id))

    fixture.manager.fetchAttachment(
      attachment, at: .direct(contactID: contact.id, messageID: message.id))
    for _ in 0..<50 where fixture.manager.attachmentTransfers.isActive(attachment.id) {
      try await Task.sleep(for: .milliseconds(20))
    }

    XCTAssertEqual(
      fixture.manager.conversationStore.message(id: message.id, for: contact.id)?.attachments
        .first?.state, .fetchFailed)
  }

  func testAGroupsFormerRelayIsRemembered() async throws {
    let fixture = try await makeFixture()
    let old = "wss://old.invalid/ws"
    try await fixture.manager.createGroup(
      name: "Birds", memberIDs: [], relayURL: try XCTUnwrap(URL(string: old)))
    let group = try XCTUnwrap(fixture.manager.groups.first)
    try await fixture.manager.changeGroupRelay(
      group, to: try XCTUnwrap(URL(string: "wss://new.invalid/ws")))
    XCTAssertEqual(
      fixture.manager.groupConversations[group.groupID]?.formerRelays?.urls, [old])
  }
}
