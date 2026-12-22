import Foundation
import PigeonClientSDK
import PigeonFFI
import XCTest

@testable import Pigeon

final class MessageAttachmentIDTests: XCTestCase {
  private func twoChunkPointer() throws -> PigeonAttachmentPointer {
    let size = attachmentLimits().chunkBytes + 1
    let sealer = try PigeonAttachmentSealer(size: size)
    for index in 0..<sealer.chunkCount() {
      let length = Int(try sealer.chunkPlaintextLen(index: index))
      _ = try sealer.seal(index: index, plaintext: Data(count: length))
    }
    let encoded = try sealer.pointer(
      relayUrl: "wss://relay.example",
      description: AttachmentDescription(
        mediaType: "video/mp4", fileName: nil, width: 4, height: 3, durationMs: 1,
        thumbnail: Data()))
    return try PigeonAttachmentPointer(encoded: encoded)
  }

  private func replacingSecondLocator(of pointer: PigeonAttachmentPointer) throws
    -> PigeonAttachmentPointer
  {
    var encoded = pointer.encoded
    let range = try XCTUnwrap(encoded.range(of: pointer.chunkLocators[1]))
    encoded.replaceSubrange(range, with: Data(repeating: 0xAB, count: range.count))
    return try PigeonAttachmentPointer(encoded: encoded)
  }

  func testPointersThatShareAFirstChunkNameDifferentMedia() throws {
    let honest = try twoChunkPointer()
    let forged = try replacingSecondLocator(of: honest)
    XCTAssertEqual(forged.chunkLocators[0], honest.chunkLocators[0])
    XCTAssertNotEqual(forged.chunkLocators[1], honest.chunkLocators[1])

    XCTAssertNotEqual(MessageAttachment.id(of: forged), MessageAttachment.id(of: honest))
  }

  func testTheSamePointerAlwaysNamesTheSameMedia() throws {
    let pointer = try twoChunkPointer()
    let decoded = try PigeonAttachmentPointer(encoded: pointer.encoded)

    XCTAssertEqual(MessageAttachment.id(of: decoded), MessageAttachment.id(of: pointer))
  }

  func testAnUnfetchedAttachmentFromAnEarlierBuildIsRenamedByItsWholePointer() throws {
    let pointer = try twoChunkPointer()
    let earlier = MessageAttachment(
      id: pointer.chunkLocators[0].hexEncoded, mediaType: pointer.mediaType, fileName: nil,
      size: pointer.size, width: pointer.width, height: pointer.height,
      durationMilliseconds: pointer.durationMilliseconds, thumbnail: Data(),
      pointer: pointer.encoded, state: .remote)

    let decoded = try JSONDecoder().decode(
      MessageAttachment.self, from: JSONEncoder().encode(earlier))

    XCTAssertEqual(decoded.id, MessageAttachment.id(of: pointer))
  }

  func testAStoredAttachmentFromAnEarlierBuildKeepsTheNameItsMediaIsSavedUnder() throws {
    let pointer = try twoChunkPointer()
    let earlier = MessageAttachment(
      id: pointer.chunkLocators[0].hexEncoded, mediaType: pointer.mediaType, fileName: nil,
      size: pointer.size, width: pointer.width, height: pointer.height,
      durationMilliseconds: pointer.durationMilliseconds, thumbnail: Data(),
      pointer: pointer.encoded, state: .stored)

    let decoded = try JSONDecoder().decode(
      MessageAttachment.self, from: JSONEncoder().encode(earlier))

    XCTAssertEqual(decoded.id, pointer.chunkLocators[0].hexEncoded)
  }
}
