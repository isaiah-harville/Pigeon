import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

/// Attachments end to end over a running pigeon-relay: upload over
/// `/blob/ws`, the pointer in the message, and the fetch on the other side.
extension LiveRelayTests {
  func testAFileSentOverTheRelayOpensOnTheOtherSide() async throws {
    let a = try launch("Alice")
    let b = try launch("Bob")
    try await eventually("both mailboxes authenticated") {
      a.relay?.linkState == .online && b.relay?.linkState == .online
    }
    try await pair(requester: b, accepter: a)
    let plaintext = Data((0..<(2 * 1024 * 1024 + 4321)).map { UInt8(truncatingIfNeeded: $0 &* 7) })
    let prepared = try prepareFile(plaintext, name: "field-notes.bin")

    let aliceOnBob = try XCTUnwrap(b.contacts.first { $0.id == a.myMemberID })
    try b.send(
      "notes", attachments: [prepared], includingLocation: false, replySnippet: nil,
      to: aliceOnBob)
    try await eventually("Alice receives Bob's attachment") {
      self.received(a, from: b)?.attachments.count == 1
    }
    let bobOnAlice = try XCTUnwrap(a.contacts.first { $0.id == b.myMemberID })
    let message = try XCTUnwrap(received(a, from: b))
    let attachment = try XCTUnwrap(message.attachments.first)
    XCTAssertEqual(attachment.fileName, "field-notes.bin")
    XCTAssertEqual(attachment.size, UInt64(plaintext.count))
    XCTAssertEqual(attachment.state, .remote)

    a.fetchAttachment(
      attachment, at: .direct(contactID: bobOnAlice.id, messageID: message.id))
    try await eventually("Alice fetches, verifies, and seals it") {
      self.received(a, from: b)?.attachments.first?.state == .stored
    }
    XCTAssertEqual(try a.mediaStore?.data(attachment.id), plaintext)
    XCTAssertEqual(
      b.messages(with: aliceOnBob).last { $0.mine }?.attachments.first?.state, .stored)
  }

  func testAPhotoSentToAGroupOpensForAnotherMember() async throws {
    let a = try launch("Alice")
    let b = try launch("Bob")
    try await eventually("both mailboxes authenticated") {
      a.relay?.linkState == .online && b.relay?.linkState == .online
    }
    try await pair(requester: b, accepter: a)
    try await a.createGroup(
      name: "Birds", memberIDs: [try XCTUnwrap(b.myMemberID)], relayURL: relayURL)
    try await eventually("Bob joins and the group registers") {
      b.groups.first?.memberIdentities.contains(b.myID) == true
        && a.pendingGroupRegistrationIDs.isEmpty
    }
    let group = try XCTUnwrap(a.groups.first)
    let photo = try MediaPreparer.preparePhoto(at: try photoFile())
    let sent = try Data(contentsOf: photo.variant(includingLocation: false).url)

    try a.sendGroupMessage(
      "", attachments: [photo], includingLocation: false, in: group, replyToMessageID: nil)
    try await eventually("Bob receives the photo") {
      self.groupAttachments(b, group.groupID).count == 1
    }
    let entry = try XCTUnwrap(
      b.groupConversations[group.groupID]?.messages.last { !$0.attachments.isEmpty })
    let attachment = try XCTUnwrap(entry.attachments.first)
    XCTAssertEqual(attachment.kind, .photo)
    XCTAssertFalse(attachment.thumbnail.isEmpty)

    b.fetchAttachment(attachment, at: .group(groupID: group.groupID, entryID: entry.id))
    try await eventually("Bob fetches and seals the photo") {
      self.groupAttachments(b, group.groupID).first?.state == .stored
    }
    XCTAssertEqual(try b.mediaStore?.data(attachment.id), sent)
    let own = groupAttachments(a, group.groupID)
    XCTAssertEqual(own.map(\.state), [.stored])
    XCTAssertTrue(a.mediaStore?.contains(try XCTUnwrap(own.first).id) == true)
  }

  private func received(_ manager: SessionManager, from peer: SessionManager) -> ChatMessage? {
    guard let contact = manager.contacts.first(where: { $0.id == peer.myMemberID }) else {
      return nil
    }
    return manager.messages(with: contact).last { !$0.mine && !$0.attachments.isEmpty }
  }

  private func groupAttachments(_ manager: SessionManager, _ groupID: Data) -> [MessageAttachment] {
    (manager.groupConversations[groupID]?.messages ?? [])
      .filter { !$0.id.hasPrefix(SessionManager.localGroupEntryPrefix) }
      .flatMap(\.attachments)
  }

  private func prepareFile(_ data: Data, name: String) throws -> PreparedAttachment {
    let directory = FileManager.default.temporaryDirectory
      .appendingPathComponent(UUID().uuidString, isDirectory: true)
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: directory) }
    let url = directory.appendingPathComponent(name)
    try data.write(to: url)
    return try MediaPreparer.prepareFile(at: url)
  }

  private func photoFile() throws -> URL {
    let context = try XCTUnwrap(
      CGContext(
        data: nil, width: 640, height: 480, bitsPerComponent: 8, bytesPerRow: 0,
        space: CGColorSpaceCreateDeviceRGB(),
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
    context.setFillColor(CGColor(red: 0.1, green: 0.6, blue: 0.4, alpha: 1))
    context.fill(CGRect(x: 0, y: 0, width: 640, height: 480))
    let jpeg = try XCTUnwrap(BoundedImage.jpeg(try XCTUnwrap(context.makeImage()), quality: 0.9))
    let url = FileManager.default.temporaryDirectory.appendingPathComponent("\(UUID()).jpg")
    try jpeg.write(to: url)
    addTeardownBlock { try? FileManager.default.removeItem(at: url) }
    return url
  }
}
