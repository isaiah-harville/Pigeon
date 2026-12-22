import XCTest

@testable import Pigeon

final class MessageSearchTests: XCTestCase {
  private let maya = ConversationID.direct(Data([1]))
  private let hike = ConversationID.group(Data([2]))
  private let day = Date(timeIntervalSince1970: 1_000_000)

  private func message(_ id: String, _ text: String, minutes: Double) -> MessageSearch.Message {
    MessageSearch.Message(
      id: id, text: text, date: day.addingTimeInterval(minutes * 60), mine: false)
  }

  private var chats: [MessageSearch.Chat] {
    [
      MessageSearch.Chat(
        id: maya, name: "Maya Chen",
        messages: [message("m1", "Are we still on for 7?", minutes: 1)]),
      MessageSearch.Chat(
        id: hike, name: "Weekend hike",
        messages: [
          message("g1", "Trailhead at 8, bring water", minutes: 2),
          message("g2", "Café after? Water is on me", minutes: 3),
        ]),
    ]
  }

  func testMatchesIgnoreCaseAndAccentsAndListNewestFirst() {
    let results = MessageSearch.run("WATER", in: chats)

    XCTAssertEqual(results.hits.map(\.messageID), ["g2", "g1"])
    XCTAssertEqual(MessageSearch.run("cafe", in: chats).hits.map(\.messageID), ["g2"])
  }

  func testChatNamesMatchSeparatelyFromMessages() {
    let results = MessageSearch.run("maya", in: chats)

    XCTAssertEqual(results.chats, [maya])
    XCTAssertTrue(results.hits.isEmpty)
  }

  func testBlankQueryFindsNothing() {
    XCTAssertEqual(MessageSearch.run("  \n", in: chats), MessageSearch.Results())
  }

  func testSnippetIsOneLineAroundTheMatchWithEllipses() {
    let text = String(repeating: "a", count: 50) + "\nneedle\n" + String(repeating: "b", count: 50)
    let range = text.range(of: "needle")!

    let snippet = MessageSearch.snippet(text, around: range)

    XCTAssertFalse(snippet.contains("\n"))
    XCTAssertTrue(snippet.hasPrefix("…"))
    XCTAssertTrue(snippet.hasSuffix("…"))
    XCTAssertTrue(snippet.contains("needle"))
  }

  func testHitsAreCapped() {
    let many = (0..<(MessageSearch.maximumHits + 10)).map { message("x\($0)", "ping", minutes: 0) }
    let results = MessageSearch.run(
      "ping", in: [MessageSearch.Chat(id: maya, name: "Maya", messages: many)])

    XCTAssertEqual(results.hits.count, MessageSearch.maximumHits)
  }
}
