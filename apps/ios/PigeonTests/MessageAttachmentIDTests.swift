import Foundation
import XCTest

@testable import Pigeon
@testable import PigeonFFI

final class MessageAttachmentIDTests: XCTestCase {
  private func twoChunkPointer() throws -> PigeonAttachmentPointer {
    var pointer = Pigeon_Wire_V1_AttachmentPointer()
    pointer.relayURL = "wss://relay.example"
    pointer.chunkLocators = [Data(repeating: 1, count: 32), Data(repeating: 2, count: 32)]
    pointer.size = 5
    pointer.mediaType = "video/mp4"
    return PigeonAttachmentPointer(proto: pointer)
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
