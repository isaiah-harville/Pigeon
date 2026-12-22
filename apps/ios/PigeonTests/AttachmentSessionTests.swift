import Foundation
import PigeonClientSDK
import PigeonFFI
import XCTest

@testable import Pigeon

extension SessionCoreIntegrationTests {
  private func pointer(thumbnail: Data) throws -> PigeonAttachmentPointer {
    let sealer = try PigeonAttachmentSealer(size: 3)
    _ = try sealer.seal(index: 0, plaintext: Data("abc".utf8))
    let encoded = try sealer.pointer(
      relayUrl: "wss://relay.example",
      description: AttachmentDescription(
        mediaType: "image/jpeg", fileName: nil, width: 4, height: 3, durationMs: 0,
        thumbnail: thumbnail))
    return try PigeonAttachmentPointer(encoded: encoded)
  }

  func testAReceivedPhotoIsRecordedWithItsThumbnailAndNotFetched() throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    let peer = try makeCorePeer(seedByte: 63)
    let contact = try fixture.manager.establishChat(with: peer)
    let attachment = try pointer(thumbnail: Data([0xFF, 0xD8, 0xFF]))
    let event = PigeonCoreEvent(
      id: "direct-photo",
      body: .directApplicationReceived(
        PigeonDirectApplicationReceivedEvent(
          senderIdentity: peer.identity.rootPublicKey, senderMemberID: contact.id,
          application: PigeonDirectApplication(
            id: "33333333-3333-3333-3333-333333333333",
            body: .message(
              PigeonDirectMessage(
                text: "", senderTimestampMilliseconds: 1, attachments: [attachment]))))))

    try fixture.manager.absorbCoreEvents([event])

    let message = try XCTUnwrap(fixture.manager.conversationStore.messages(for: contact.id).last)
    XCTAssertEqual(message.text, "")
    XCTAssertEqual(message.attachments.count, 1)
    XCTAssertEqual(message.attachments.first?.state, .remote)
    XCTAssertEqual(message.attachments.first?.thumbnail, Data([0xFF, 0xD8, 0xFF]))
    XCTAssertEqual(message.attachments.first?.id, MessageAttachment.id(of: attachment))
    XCTAssertEqual(message.attachments.summary, "Photo")
    XCTAssertFalse(fixture.manager.attachmentTransfers.isActive(message.attachments[0].id))
  }

  func testAnUploadCutOffByARelaunchShowsFailedWithRetry() throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    let peer = try makeCorePeer(seedByte: 64)
    let contact = try fixture.manager.establishChat(with: peer)
    var message = ChatMessage(mine: true, text: "look", pending: true)
    message.attachments = [
      MessageAttachment(
        id: MessageAttachment.localID(), mediaType: "image/jpeg", fileName: nil, size: 3,
        width: 4, height: 3, durationMilliseconds: 0, thumbnail: Data(), pointer: nil,
        state: .uploading)
    ]
    XCTAssertTrue(fixture.manager.record(message, for: contact.id))

    fixture.manager.failInterruptedUploads()

    let failed = try XCTUnwrap(
      fixture.manager.conversationStore.message(id: message.id, for: contact.id))
    XCTAssertEqual(failed.delivery, .failed)
    XCTAssertEqual(failed.attachments.first?.state, .uploadFailed)
    XCTAssertTrue(failed.attachments.first?.needsRetry == true)
  }

  func testDeletingAChatDeletesItsMedia() throws {
    let fixture = try makeFixture()
    defer { wipeStoreFamily(fixture.store) }
    try fixture.manager.attachStore(fixture.store)
    let store = try XCTUnwrap(fixture.manager.mediaStore)
    defer { _ = store.wipe() }
    let peer = try makeCorePeer(seedByte: 65)
    let contact = try fixture.manager.establishChat(with: peer)
    let source = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try Data("photo".utf8).write(to: source)
    defer { try? FileManager.default.removeItem(at: source) }
    let id = MessageAttachment.localID()
    try store.save(id, from: source)
    var message = ChatMessage(mine: false, text: "")
    message.attachments = [
      MessageAttachment(
        id: id, mediaType: "image/jpeg", fileName: nil, size: 5, width: 1, height: 1,
        durationMilliseconds: 0, thumbnail: Data(), pointer: nil, state: .stored)
    ]
    XCTAssertTrue(fixture.manager.record(message, for: contact.id))

    fixture.manager.deleteConversation(with: contact)

    XCTAssertFalse(store.contains(id))
  }

  func testGroupHistoryFromBeforeAttachmentsStillLoads() throws {
    let entry = GroupChatEntry(
      id: "id", senderIdentity: nil, mine: true, content: .message("hi", replyToMessageID: nil),
      epoch: 1)
    var object = try XCTUnwrap(
      JSONSerialization.jsonObject(with: JSONEncoder().encode(entry)) as? [String: Any])
    object["attachments"] = nil

    let decoded = try JSONDecoder().decode(
      GroupChatEntry.self, from: JSONSerialization.data(withJSONObject: object))

    XCTAssertEqual(decoded.attachments, [])
    XCTAssertEqual(decoded.content, entry.content)
  }

  func testAttachmentsSurviveTheHistoryRoundTrip() throws {
    var message = ChatMessage(mine: false, text: "")
    message.attachments = [MessageAttachment(received: try pointer(thumbnail: Data([1])))]

    let decoded = try JSONDecoder().decode(
      ChatMessage.self, from: JSONEncoder().encode(message))

    XCTAssertEqual(decoded.attachments, message.attachments)
  }
}
