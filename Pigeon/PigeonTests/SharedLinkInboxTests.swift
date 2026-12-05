import Foundation
import XCTest

@testable import Pigeon

final class SharedLinkInboxTests: XCTestCase {
  private let directory = FileManager.default.temporaryDirectory
    .appendingPathComponent("shared-link-\(UUID().uuidString)", isDirectory: true)
  private var inbox: SharedLinkInbox {
    SharedLinkInbox(fileURL: directory.appendingPathComponent("SharedLink.json"))
  }

  override func setUpWithError() throws {
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
  }

  override func tearDownWithError() throws {
    try? FileManager.default.removeItem(at: directory)
  }

  private func link(_ url: String?, _ text: String?) throws -> SharedLink {
    try XCTUnwrap(SharedLink(url: url.flatMap(URL.init(string:)), text: text))
  }

  func testTakenShareMatchesWhatTheExtensionStored() throws {
    let shared = try link("https://example.com/a?b=c", "Worth a read")
    try inbox.put(shared)
    XCTAssertEqual(inbox.take(), shared)
  }

  func testShareIsOfferedOnceBecauseTakingDeletesIt() throws {
    try inbox.put(try link("https://example.com", nil))
    XCTAssertNotNil(inbox.take())
    XCTAssertNil(inbox.take())
    XCTAssertFalse(FileManager.default.fileExists(atPath: inbox.fileURL.path))
  }

  func testLatestShareReplacesAnEarlierOne() throws {
    try inbox.put(try link("https://example.com/first", nil))
    try inbox.put(try link(nil, "second"))
    XCTAssertEqual(inbox.take(), try link(nil, "second"))
    XCTAssertNil(inbox.take())
  }

  func testEmptyInboxHasNothingToTake() {
    XCTAssertNil(inbox.take())
  }

  func testOnlyBoundedWebURLsAreKept() throws {
    XCTAssertNil(SharedLink(url: URL(string: "file:///etc/hosts"), text: nil))
    XCTAssertNil(SharedLink(url: URL(string: "javascript:alert(1)"), text: "  \n"))
    let long = "https://example.com/" + String(repeating: "a", count: SharedLink.maximumURLBytes)
    XCTAssertNil(SharedLink(url: URL(string: long), text: nil))
    XCTAssertEqual(try link("HTTP://example.com", nil).url?.host, "example.com")
  }

  func testLongTextIsCutOnACharacterBoundaryToFitTheBound() throws {
    let text = String(repeating: "\u{1F426}", count: SharedLink.maximumTextBytes)
    let kept = try XCTUnwrap(try link(nil, text).text)
    XCTAssertLessThanOrEqual(kept.utf8.count, SharedLink.maximumTextBytes)
    XCTAssertEqual(kept.utf8.count, SharedLink.maximumTextBytes / 4 * 4)
    XCTAssertTrue(kept.allSatisfy { $0 == "\u{1F426}" })
  }

  func testOversizedOrMalformedFileIsDiscardedUnused() throws {
    try Data(count: SharedLinkInbox.maximumFileBytes + 1).write(to: inbox.fileURL)
    XCTAssertNil(inbox.take())
    XCTAssertFalse(FileManager.default.fileExists(atPath: inbox.fileURL.path))

    try Data(#"{"url":"file:///etc/hosts"}"#.utf8).write(to: inbox.fileURL)
    XCTAssertNil(inbox.take())
  }

  func testDraftPutsTheURLAfterTheTextUnlessTheTextHasIt() throws {
    XCTAssertEqual(
      try link("https://example.com/a", "Look").draftText, "Look\nhttps://example.com/a")
    XCTAssertEqual(
      try link("https://example.com/a", "See https://example.com/a").draftText,
      "See https://example.com/a")
    XCTAssertEqual(try link("https://example.com/a", nil).draftText, "https://example.com/a")
    XCTAssertEqual(try link(nil, "Just text").draftText, "Just text")
  }

  @MainActor
  func testSharedDraftPrefillsOnlyTheChosenChatAndOnlyOnce() throws {
    let identity = try IdentityManager(store: InMemoryKeyStore(seed: randomSeed()))
    let manager = SessionManager(identity: identity, mesh: MeshService(transport: NoopTransport()))
    let chosen = Data(repeating: 1, count: 32)
    manager.pendingSharedDraft = SharedDraft(chatID: chosen, text: "hello")

    XCTAssertNil(manager.takeSharedDraft(for: Data(repeating: 2, count: 32)))
    XCTAssertEqual(manager.takeSharedDraft(for: chosen), "hello")
    XCTAssertNil(manager.takeSharedDraft(for: chosen))
  }
}
