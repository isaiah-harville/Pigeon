import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

@MainActor
final class MessageLinksTests: XCTestCase {
  func testDetectsWebLinksEmailAddressesAndPhoneNumbers() {
    let text = "docs at https://pigeon.example/docs, mail a@pigeon.example, call +1 (415) 555-0100"
    let links = MessageLinks.detect(in: text)

    XCTAssertEqual(links.map(\.kind), [.web, .email, .phone])
    XCTAssertEqual(
      links.map(\.text), ["https://pigeon.example/docs", "a@pigeon.example", "+1 (415) 555-0100"])
    XCTAssertEqual(links[1].url.scheme, "mailto")
    XCTAssertEqual(links[2].url.absoluteString, "tel:+14155550100")
  }

  func testAttributedTextMakesEachLinkTappable() {
    let text = "see example.com now"
    let attributed = MessageLinks.attributed(text, links: MessageLinks.detect(in: text))
    let linked = attributed.runs.compactMap { run in
      run.link.map { (String(attributed[run.range].characters), $0) }
    }

    XCTAssertEqual(linked.map(\.0), ["example.com"])
    XCTAssertEqual(linked.first?.1.host(), "example.com")
  }

  func testPreviewCandidateIsTheFirstPublicWebLinkAsTheTextShowsIt() {
    XCTAssertEqual(
      MessageLinks.previewCandidate(in: "try example.com/a and https://other.example"),
      "https://example.com/a")
    XCTAssertEqual(
      MessageLinks.previewCandidate(in: "see https://аpple.com/x"), "https://аpple.com/x",
      "the link is kept as written so the core finds it in the text")
    XCTAssertNil(MessageLinks.previewCandidate(in: "mail a@pigeon.example"))
    XCTAssertNil(MessageLinks.previewCandidate(in: "router at http://192.168.1.1/admin"))
    XCTAssertNil(MessageLinks.previewCandidate(in: "dev at http://printer.local/"))
    for local in [
      "localhost.", "printer.local.", "router.home.arpa.", "0x7f.0.0.1", "0177.0.0.1", "127.1",
      "10.0.0.0x1", "example.com.", "[::1]", "１２７.0.0.1",
    ] {
      XCTAssertFalse(LinkHost.isFetchable(URL(string: "http://\(local)/a")), local)
    }
    for name in ["example.com", "0x7f.example", "1.2.3.example", "xn--pple-43d.com"] {
      XCTAssertTrue(LinkHost.isFetchable(URL(string: "https://\(name)/a")), name)
    }
    XCTAssertNil(
      MessageLinks.previewCandidate(in: "join https://pigeonwire.app/group#ticket=abc"),
      "Pigeon's own links are never fetched")
  }

  func testUnicodeAndPunycodeHostsAreShownInASCIIAndFlagged() {
    let lookalike = LinkHost.display(URL(string: "https://аpple.com/x"))
    XCTAssertEqual(lookalike.host, "xn--pple-43d.com")
    XCTAssertTrue(lookalike.isUnusual)

    let plain = LinkHost.display(URL(string: "https://www.Apple.com/x"))
    XCTAssertEqual(plain.host, "apple.com")
    XCTAssertFalse(plain.isUnusual)
  }

  func testMetadataPrefersOpenGraphAndCleansText() {
    let html = """
      <html><head><title>Fallback</title>
      <meta name="description" content="plain description">
      <meta property="og:title" content="Pigeon &amp; friends\u{202E}">
      <meta property='og:site_name' content='Pigeon'>
      <meta content="Private &#8212; offline
        messages" property="og:description">
      </head><body><meta property="og:title" content="ignored"></body></html>
      """
    XCTAssertEqual(
      LinkPreviewMetadata(html: html),
      LinkPreviewMetadata(
        title: "Pigeon & friends", siteName: "Pigeon", description: "Private — offline messages"))
  }

  func testMetadataFallsBackToTheTitleTagAndCutsToTheWireBounds() {
    let long = String(repeating: "é", count: 400)
    let metadata = LinkPreviewMetadata(html: "<head><title>\(long)</title></head>")
    XCTAssertEqual(metadata.title.utf8.count, LinkPreviewMetadata.maximumTextBytes)
    XCTAssertTrue(metadata.description.isEmpty)
    XCTAssertTrue(LinkPreviewMetadata(html: "<p>no head</p>").isEmpty)
  }

  func testRemovingAPreviewKeepsItOffForThatLink() async {
    let draft = LinkPreviewDraft(
      fetch: { Self.preview(url: $0) }, isEnabled: { true }, debounce: .zero)
    draft.update(for: "see https://pigeon.example")
    await waitUntilSettled(draft)
    XCTAssertEqual(draft.preview(for: "see https://pigeon.example")?.title, "Pigeon")

    draft.remove()
    draft.update(for: "see https://pigeon.example, nice")
    await waitUntilSettled(draft)
    XCTAssertEqual(draft.state, .removed(link: "https://pigeon.example"))
    XCTAssertNil(draft.preview(for: "see https://pigeon.example, nice"))

    draft.update(for: "see https://other.example")
    await waitUntilSettled(draft)
    XCTAssertEqual(draft.preview(for: "see https://other.example")?.url, "https://other.example")
  }

  func testAPreviewIsSentOnlyWithTheLinkItDescribes() async {
    let draft = LinkPreviewDraft(
      fetch: { Self.preview(url: $0) }, isEnabled: { true }, debounce: .zero)
    draft.update(for: "see https://pigeon.example")
    await waitUntilSettled(draft)
    XCTAssertNil(draft.preview(for: "the link is gone"))
    XCTAssertNil(draft.preview(for: "see https://other.example"))
  }

  func testTurningPreviewsOffNeverFetches() async {
    let fetches = FetchCounter()
    let draft = LinkPreviewDraft(
      fetch: { link in
        await fetches.increment()
        return Self.preview(url: link)
      }, isEnabled: { false }, debounce: .zero)
    draft.update(for: "see https://pigeon.example")
    await Task.yield()
    let count = await fetches.count
    XCTAssertEqual(count, 0)
    XCTAssertEqual(draft.state, .idle)
    XCTAssertNil(draft.preview(for: "see https://pigeon.example"))
  }

  func testAPreviewSurvivesHistoryRoundTripAndOldHistoryDecodes() throws {
    var message = ChatMessage(mine: true, text: "see https://pigeon.example")
    message.linkPreview = Self.preview(url: "https://pigeon.example")
    let decoded = try JSONDecoder().decode(
      ChatMessage.self, from: JSONEncoder().encode(message))
    XCTAssertEqual(decoded.linkPreview, message.linkPreview)

    let old = Data(#"{"mine":false,"text":"hi"}"#.utf8)
    XCTAssertNil(try JSONDecoder().decode(ChatMessage.self, from: old).linkPreview)
  }

  func testAnEditThatKeepsTheLinkKeepsItsPreview() {
    var message = ChatMessage(mine: true, text: "see https://www.apple.com")
    message.linkPreview = Self.preview(url: "https://www.apple.com")

    message.applyEdit("see https://www.apple.com today", at: Date())
    XCTAssertEqual(message.linkPreview?.url, "https://www.apple.com")

    message.applyEdit("never mind", at: Date())
    XCTAssertNil(message.linkPreview)
  }

  nonisolated private static func preview(url: String) -> MessageLinkPreview {
    MessageLinkPreview(
      url: url, title: "Pigeon", siteName: "Pigeon", description: "Private messages",
      imageAttachmentIndex: nil)
  }

  private func waitUntilSettled(_ draft: LinkPreviewDraft) async {
    for _ in 0..<100 {
      if case .loading = draft.state {
        try? await Task.sleep(for: .milliseconds(10))
      } else {
        return
      }
    }
  }
}

private actor FetchCounter {
  private(set) var count = 0
  func increment() { count += 1 }
}
