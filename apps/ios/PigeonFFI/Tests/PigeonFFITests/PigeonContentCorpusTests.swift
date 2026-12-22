import Foundation
import SwiftProtobuf
import XCTest

@testable import PigeonFFI

/// The app's chat content against `proto/content/app.json`, which
/// `pigeon-client` also reads and writes, so apps on either exchange it.
final class PigeonContentCorpusTests: XCTestCase {
  private static let target = "6F9619FF-8B86-4D01-B42D-00CF4FC964FF"
  private static let groupTarget = "00112233445566778899aabbccddeeff"
  private static let text = "read https://pigeon.example/docs"
  private static let sentAt: Int64 = 1_700_000_000_000
  private static let preview = PigeonLinkPreview(
    url: "https://pigeon.example/docs", title: "Pigeon docs", siteName: "Pigeon",
    description: "Private messages.", imageAttachmentIndex: nil)

  private static let direct: [(String, PigeonDirectApplication.Body)] = [
    (
      "direct_message",
      .message(
        PigeonDirectMessage(
          text: text, senderTimestampMilliseconds: sentAt, replySnippet: "where are the docs?",
          linkPreview: preview))
    ),
    ("direct_reaction", .reaction(messageID: target, emoji: "🕊️")),
    ("direct_reaction_removed", .reaction(messageID: target, emoji: nil)),
    ("direct_ephemeral_on", .ephemeralState(enabled: true)),
    ("direct_ephemeral_off", .ephemeralState(enabled: false)),
    ("direct_screenshot", .screenshotNotice),
    ("direct_relay", .relayRecommendation(urls: ["wss://relay.example/ws"])),
  ]

  func testDirectContentIsTheCorpus() throws {
    let corpus = try Self.corpus()
    for (name, body) in Self.direct {
      let application = PigeonDirectApplication(id: Self.id(name), body: body)
      let golden = try XCTUnwrap(corpus[name], name)
      XCTAssertEqual(Self.hex(try application.proto()), golden, name)
      let read = try PigeonDirectApplication(
        proto: Pigeon_Wire_V1_DirectApplication(serializedBytes: Self.bytes(golden)))
      XCTAssertEqual(read, application, name)
    }
  }

  func testGroupContentIsTheCorpus() throws {
    let corpus = try Self.corpus()
    let group = Data(repeating: 7, count: 32)
    let message = PigeonSendGroupMessage(
      groupID: group, messageID: "send-group-message:corpus", body: Data(Self.text.utf8),
      senderTimestampMilliseconds: Self.sentAt, replyToMessageID: Self.groupTarget,
      linkPreview: Self.preview)
    XCTAssertEqual(Self.hex(message.proto()), corpus["group_message"])
    for (name, emoji) in [("group_reaction", "🕊️"), ("group_reaction_removed", nil)] {
      let reaction = PigeonSendGroupReaction(
        groupID: group, targetMessageID: Self.groupTarget, reaction: emoji,
        senderTimestampMilliseconds: Self.sentAt)
      XCTAssertEqual(Self.hex(reaction.proto()), corpus[name], name)
    }
    XCTAssertEqual(corpus.count, Self.direct.count + 3, "every entry is checked")
  }

  private static func id(_ name: String) -> String {
    let index = direct.firstIndex { $0.0 == name } ?? 0
    return "00000000-0000-4000-8000-00000000000\(index)"
  }

  private static func corpus() throws -> [String: String] {
    let repository = (0..<6).reduce(URL(fileURLWithPath: #filePath)) { url, _ in
      url.deletingLastPathComponent()
    }
    let file = repository.appendingPathComponent("proto/content/app.json")
    return try JSONDecoder().decode([String: String].self, from: Data(contentsOf: file))
  }

  private static func hex(_ message: some SwiftProtobuf.Message) -> String {
    ((try? message.serializedData()) ?? Data()).map { String(format: "%02x", $0) }.joined()
  }

  private static func bytes(_ hex: String) -> Data {
    let digits = Array(hex)
    return Data(
      stride(from: 0, to: digits.count, by: 2).compactMap {
        UInt8(String(digits[$0..<$0 + 2]), radix: 16)
      })
  }
}
