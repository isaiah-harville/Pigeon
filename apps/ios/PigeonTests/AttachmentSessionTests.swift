import Foundation
import PigeonClientSDK
import XCTest

@testable import Pigeon

extension SessionEngineTests {
  private func received(thumbnail: Data) -> Attachment {
    Attachment(
      mediaType: "image/jpeg", fileName: nil, size: 3, width: 4, height: 3, durationMs: 0,
      thumbnail: thumbnail, pointer: Data("pointer".utf8))
  }

  func testAReceivedPhotoIsRecordedWithItsThumbnailAndNotFetched() async throws {
    let fixture = try await makeFixture()
    let contact = try await addPeer("Bob", to: fixture)
    let attachment = received(thumbnail: Data([0xFF, 0xD8, 0xFF]))
    fixture.state.events = [
      Event(
        id: "direct-photo",
        body: .message(
          from: ContactRef(memberId: contact.id.hexEncoded, name: "Bob"),
          messageId: UUID().uuidString, text: "", request: false, sentAtMs: 1, replyQuote: nil,
          linkPreview: nil, attachments: [attachment]))
    ]
    fixture.manager.absorbEngineEvents()

    let message = try XCTUnwrap(fixture.manager.conversationStore.messages(for: contact.id).last)
    XCTAssertEqual(message.text, "")
    XCTAssertEqual(message.attachments.count, 1)
    XCTAssertEqual(message.attachments.first?.state, .remote)
    XCTAssertEqual(message.attachments.first?.thumbnail, Data([0xFF, 0xD8, 0xFF]))
    XCTAssertEqual(
      message.attachments.first?.id, MessageAttachment.id(ofPointer: attachment.pointer))
    XCTAssertEqual(message.attachments.summary, "Photo")
    XCTAssertFalse(fixture.manager.attachmentTransfers.isActive(message.attachments[0].id))
  }

  func testAnUploadCutOffByARelaunchShowsFailedWithRetry() async throws {
    let fixture = try await makeFixture()
    let contact = try await addPeer("Bob", to: fixture)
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

  func testDeletingAChatDeletesItsMedia() async throws {
    let fixture = try await makeFixture()
    let store = try XCTUnwrap(fixture.manager.mediaStore)
    defer { _ = store.wipe() }
    let contact = try await addPeer("Bob", to: fixture)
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
      id: "id", sender: nil, mine: true, content: .message("hi", replyToMessageID: nil))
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
    message.attachments = [MessageAttachment(received: received(thumbnail: Data([1])))]

    let decoded = try JSONDecoder().decode(
      ChatMessage.self, from: JSONEncoder().encode(message))

    XCTAssertEqual(decoded.attachments, message.attachments)
  }

  func testAPhotoIsUploadedFromAPlaintextFileThatIsGoneAfterwards() async throws {
    let fixture = try await makeFixture()
    let contact = try await addPeer("Bob", to: fixture)
    let store = try XCTUnwrap(fixture.manager.mediaStore)
    let source = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    try Data("photo".utf8).write(to: source)
    defer { try? FileManager.default.removeItem(at: source) }
    let id = MessageAttachment.localID()
    try store.save(id, from: source)
    var message = ChatMessage(mine: true, text: "look", pending: true)
    message.attachments = [
      MessageAttachment(
        id: id, mediaType: "image/jpeg", fileName: nil, size: 5, width: 1, height: 1,
        durationMilliseconds: 0, thumbnail: Data([1]), pointer: nil,
        state: .uploading)
    ]
    XCTAssertTrue(fixture.manager.record(message, for: contact.id))

    fixture.manager.uploadDirectAttachments(messageID: message.id, contactID: contact.id)
    for _ in 0..<50 where fixture.manager.attachmentTransfers.isActive(message.id.uuidString) {
      try await Task.sleep(for: .milliseconds(20))
    }
    await fixture.bus.settle()

    let sent = try XCTUnwrap(
      fixture.manager.conversationStore.message(id: message.id, for: contact.id))
    XCTAssertEqual(sent.delivery, .delivered)
    XCTAssertEqual(sent.attachments.first?.id, id, "this device never fetches its own upload")
    XCTAssertNotNil(sent.attachments.first?.pointer)
    XCTAssertEqual(
      MediaPreparer.temporaryDirectories.filter {
        (try? FileManager.default.contentsOfDirectory(atPath: $0.path))?.isEmpty == false
      }, [])
  }
}
