import Foundation
import PigeonClientSDK
import XCTest

@testable import PigeonFFI

final class PigeonAttachmentTests: XCTestCase {
  private let relay = "wss://relay.example"

  private func description(thumbnail: Data = Data([0xFF, 0xD8])) -> AttachmentDescription {
    AttachmentDescription(
      mediaType: "image/jpeg", fileName: "photo.jpg", width: 4, height: 3, durationMs: 0,
      thumbnail: thumbnail)
  }

  private func seal(_ plaintext: Data) throws -> (pointer: Data, blobs: [Data]) {
    let sealer = try PigeonAttachmentSealer(size: UInt64(plaintext.count))
    var offset = 0
    var blobs: [Data] = []
    for index in 0..<sealer.chunkCount() {
      let length = Int(try sealer.chunkPlaintextLen(index: index))
      let chunk = try sealer.seal(
        index: index, plaintext: plaintext.subdata(in: offset..<offset + length))
      XCTAssertEqual(chunk.locator.count, 32)
      blobs.append(chunk.blob)
      offset += length
    }
    return (try sealer.pointer(relayUrl: relay, description: description()), blobs)
  }

  func testSealedChunksOpenFromThePointerAcrossTheFFI() throws {
    let limits = attachmentLimits()
    let plaintext = Data((0..<(Int(limits.chunkBytes) + 777)).map { UInt8(truncatingIfNeeded: $0) })
    let (encoded, blobs) = try seal(plaintext)

    let pointer = try PigeonAttachmentPointer(encoded: encoded)
    XCTAssertEqual(pointer.relayURL, relay)
    XCTAssertEqual(pointer.size, UInt64(plaintext.count))
    XCTAssertEqual(pointer.chunkLocators.count, 2)
    XCTAssertEqual(pointer.fileName, "photo.jpg")
    XCTAssertEqual(pointer.mediaType, "image/jpeg")

    let opener = try PigeonAttachmentOpener(pointer: pointer.encoded)
    XCTAssertEqual(opener.locators(), pointer.chunkLocators)
    var opened = Data()
    for (index, blob) in blobs.enumerated() {
      opened.append(try opener.open(index: UInt32(index), blob: blob))
    }
    XCTAssertEqual(opened, plaintext)
  }

  func testATamperedBlobDoesNotOpen() throws {
    var (encoded, blobs) = try seal(Data("hello".utf8))
    blobs[0][blobs[0].startIndex] ^= 1
    let opener = try PigeonAttachmentOpener(pointer: encoded)
    XCTAssertThrowsError(try opener.open(index: 0, blob: blobs[0]))
  }

  func testAnOversizedThumbnailIsRefusedWhenBuildingThePointer() throws {
    let sealer = try PigeonAttachmentSealer(size: 3)
    _ = try sealer.seal(index: 0, plaintext: Data("abc".utf8))
    let thumbnail = Data(count: Int(attachmentLimits().maxThumbnailBytes) + 1)
    XCTAssertThrowsError(
      try sealer.pointer(relayUrl: relay, description: description(thumbnail: thumbnail)))
  }

  func testAttachmentsRideInDirectAndGroupMessages() throws {
    let pointer = try PigeonAttachmentPointer(encoded: try seal(Data("abc".utf8)).pointer)
    let application = PigeonDirectApplication(
      id: "message",
      body: .message(
        PigeonDirectMessage(text: "", senderTimestampMilliseconds: 1, attachments: [pointer])))
    XCTAssertEqual(try PigeonDirectApplication(proto: try application.proto()), application)

    let group = PigeonSendGroupMessage(
      groupID: Data(count: 32), messageID: "id", body: Data(), senderTimestampMilliseconds: 1,
      attachments: [pointer])
    XCTAssertEqual(try group.proto().attachments.first?.serializedData(), pointer.encoded)

    var received = Pigeon_Wire_V1_GroupMessageReceived()
    received.attachments = [pointer.proto]
    XCTAssertEqual(PigeonGroupMessageReceivedEvent(proto: received).attachments, [pointer])
  }
}
