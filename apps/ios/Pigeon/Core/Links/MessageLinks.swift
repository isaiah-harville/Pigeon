import Foundation
import PigeonFFI

/// A web link, email address, or phone number found in a message's text.
struct MessageLink: Equatable, Identifiable {
  enum Kind: Equatable {
    case web
    case email
    case phone
  }

  let kind: Kind
  /// What the text shows.
  let text: String
  /// What opening it does: an http(s), mailto, or tel URL.
  let url: URL
  let range: Range<String.Index>

  var id: String { "\(range.lowerBound.utf16Offset(in: text))-\(url.absoluteString)" }
}

enum MessageLinks {
  /// Detection is bounded: longer texts are scanned only this far, and only
  /// this many links are kept.
  static let maximumScannedUTF16 = 16_384
  static let maximumLinks = 32

  private static let detector = try? NSDataDetector(
    types: NSTextCheckingResult.CheckingType.link.rawValue
      | NSTextCheckingResult.CheckingType.phoneNumber.rawValue)

  static func detect(in text: String) -> [MessageLink] {
    guard let detector else { return [] }
    let scanned = NSRange(
      location: 0, length: min((text as NSString).length, maximumScannedUTF16))
    var links: [MessageLink] = []
    detector.enumerateMatches(in: text, range: scanned) { match, _, stop in
      guard let match, let range = Range(match.range, in: text),
        let link = link(for: match, text: String(text[range]), range: range)
      else { return }
      links.append(link)
      if links.count >= maximumLinks { stop.pointee = true }
    }
    return links
  }

  private static func link(
    for match: NSTextCheckingResult, text: String, range: Range<String.Index>
  ) -> MessageLink? {
    switch match.resultType {
    case .phoneNumber:
      let dialable = text.filter { $0.isNumber || $0 == "+" }
      guard dialable.count >= 3, let url = URL(string: "tel:\(dialable)") else { return nil }
      return MessageLink(kind: .phone, text: text, url: url, range: range)
    case .link:
      guard let url = match.url, let scheme = url.scheme?.lowercased() else { return nil }
      switch scheme {
      case "mailto": return MessageLink(kind: .email, text: text, url: url, range: range)
      case "http", "https": return MessageLink(kind: .web, text: text, url: url, range: range)
      default: return nil
      }
    default:
      return nil
    }
  }

  /// The text with each link marked so SwiftUI's `Text` makes it tappable.
  static func attributed(_ text: String, links: [MessageLink]) -> AttributedString {
    var attributed = AttributedString(text)
    for link in links {
      guard let lower = AttributedString.Index(link.range.lowerBound, within: attributed),
        let upper = AttributedString.Index(link.range.upperBound, within: attributed)
      else { continue }
      attributed[lower..<upper].link = link.url
    }
    return attributed
  }

  /// The link a sender's preview describes: the first web link that is not a
  /// Pigeon link, written as the text shows it so the core can find it there.
  static func previewCandidate(in text: String) -> String? {
    detect(in: text).lazy
      .filter { $0.kind == .web && !PigeonLink.isPigeonLink($0.url) }
      .map { link in
        link.text.contains("://") ? link.text : "https://\(link.text)"
      }
      .first { LinkHost.isFetchable(URL(string: $0)) }
  }
}

/// How a link's host is shown. A host with Unicode or punycode labels is
/// shown in its ASCII form and flagged, so `аpple.com` (Cyrillic а) cannot
/// pass as `apple.com`.
enum LinkHost {
  static func display(_ url: URL?) -> (host: String, isUnusual: Bool) {
    guard let url,
      let host = URLComponents(url: url, resolvingAgainstBaseURL: false)?.encodedHost?
        .lowercased(), !host.isEmpty
    else {
      return (url?.absoluteString ?? "", false)
    }
    let unusual = host.split(separator: ".").contains { $0.hasPrefix("xn--") }
    return (host.hasPrefix("www.") ? String(host.dropFirst(4)) : host, unusual)
  }

  /// Whether the sender's phone may fetch a preview for this URL: http(s) on a
  /// public name, never an IP literal, a local name, or either one hidden by a
  /// trailing dot.
  static func isFetchable(_ url: URL?) -> Bool {
    guard let url, let scheme = url.scheme?.lowercased(), scheme == "http" || scheme == "https",
      url.user == nil, url.password == nil,
      let host = url.host()?.lowercased(), host.contains(".")
    else { return false }
    // A URL parser reads a host as an IPv4 address when its last label is a
    // decimal, octal, or hex number, whatever the others are.
    guard let last = host.split(separator: ".", omittingEmptySubsequences: false).last,
      !last.isEmpty
    else { return false }
    let isIPLiteral =
      host.hasPrefix("[") || last.hasPrefix("0x") || last.allSatisfy(\.isNumber)
    let isLocal =
      host.hasSuffix(".local") || host.hasSuffix(".localhost")
      || host.hasSuffix(".internal") || host.hasSuffix(".home.arpa")
    return !isIPLiteral && !isLocal
  }
}

extension MessageLinkPreview {
  /// Whether this preview still describes `text`: its link is the text's first
  /// previewable link, the same rule a preview is sent under.
  func stillDescribes(_ text: String) -> Bool {
    MessageLinks.previewCandidate(in: text) == url
  }
}
