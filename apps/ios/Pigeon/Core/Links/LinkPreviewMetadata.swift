import Foundation
import PigeonFFI

extension MessageLinkPreview {
  /// The preview with its sender-chosen text folded to one line and cut to
  /// the wire bounds, for a received message.
  var cleanedForDisplay: MessageLinkPreview {
    MessageLinkPreview(
      url: url,
      title: LinkPreviewMetadata.clean(title, bytes: LinkPreviewMetadata.maximumTextBytes),
      siteName: LinkPreviewMetadata.clean(siteName, bytes: LinkPreviewMetadata.maximumTextBytes),
      description: LinkPreviewMetadata.clean(
        description, bytes: LinkPreviewMetadata.maximumDescriptionBytes),
      imageAttachmentIndex: imageAttachmentIndex)
  }
}

/// The title, site name, and description a page declares in its `<head>`,
/// read with bounded work from at most `LinkPreviewFetcher.maximumBytes` of
/// HTML. Open Graph tags win over Twitter tags, which win over `<title>` and
/// `<meta name="description">`.
struct LinkPreviewMetadata: Equatable {
  static let maximumTextBytes = 512
  static let maximumDescriptionBytes = 1_024
  private static let maximumTags = 256

  var title = ""
  var siteName = ""
  var description = ""

  var isEmpty: Bool { title.isEmpty && description.isEmpty }

  init(title: String, siteName: String, description: String) {
    self.title = title
    self.siteName = siteName
    self.description = description
  }

  init(html: String) {
    let head =
      html.range(of: "</head", options: .caseInsensitive)
      .map { String(html[..<$0.lowerBound]) } ?? html
    let whole = NSRange(head.startIndex..., in: head)
    var tags: [String: String] = [:]
    for match in (Self.metaTag?.matches(in: head, range: whole) ?? []).prefix(Self.maximumTags) {
      guard let range = Range(match.range, in: head) else { continue }
      let attributes = Self.attributes(of: String(head[range]))
      guard let key = (attributes["property"] ?? attributes["name"])?.lowercased(),
        let content = attributes["content"], tags[key] == nil
      else { continue }
      tags[key] = content
    }
    let pageTitle = Self.titleTag?.firstMatch(in: head, range: whole)
      .flatMap { Range($0.range(at: 1), in: head) }.map { String(head[$0]) }

    title = Self.clean(
      tags["og:title"] ?? tags["twitter:title"] ?? pageTitle ?? "", bytes: Self.maximumTextBytes)
    siteName = Self.clean(tags["og:site_name"] ?? "", bytes: Self.maximumTextBytes)
    description = Self.clean(
      tags["og:description"] ?? tags["twitter:description"] ?? tags["description"] ?? "",
      bytes: Self.maximumDescriptionBytes)
  }

  private static let metaTag = try? NSRegularExpression(
    pattern: #"<meta\b[^>]{0,2048}>"#, options: .caseInsensitive)
  private static let titleTag = try? NSRegularExpression(
    pattern: #"<title\b[^>]{0,256}>([^<]{0,2048})</title"#, options: .caseInsensitive)
  private static let attribute = try? NSRegularExpression(
    pattern: #"([a-zA-Z][a-zA-Z:-]*)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>]+))"#)

  private static func attributes(of tag: String) -> [String: String] {
    var attributes: [String: String] = [:]
    let matches = attribute?.matches(in: tag, range: NSRange(tag.startIndex..., in: tag)) ?? []
    for match in matches {
      guard let name = Range(match.range(at: 1), in: tag) else { continue }
      let value = (2...4).lazy.compactMap { Range(match.range(at: $0), in: tag) }.first
      attributes[tag[name].lowercased()] = value.map { String(tag[$0]) } ?? ""
    }
    return attributes
  }

  /// Decodes entities, folds whitespace and control characters to single
  /// spaces, drops bidi overrides, and cuts to `bytes` of UTF-8 on a
  /// character boundary.
  static func clean(_ value: String, bytes: Int) -> String {
    let decoded = decodeEntities(value)
    var folded = ""
    var pendingSpace = false
    for scalar in decoded.unicodeScalars {
      if CharacterSet.whitespacesAndNewlines.contains(scalar)
        || CharacterSet.controlCharacters.contains(scalar)
      {
        pendingSpace = !folded.isEmpty
        continue
      }
      if (0x202A...0x202E).contains(scalar.value) || (0x2066...0x2069).contains(scalar.value) {
        continue
      }
      if pendingSpace { folded.unicodeScalars.append(" ") }
      pendingSpace = false
      folded.unicodeScalars.append(scalar)
    }
    var result = ""
    for character in folded {
      guard result.utf8.count + character.utf8.count <= bytes else { break }
      result.append(character)
    }
    return result
  }

  private static let namedEntities: [String: String] = [
    "amp": "&", "lt": "<", "gt": ">", "quot": "\"", "apos": "'", "nbsp": " ",
    "#39": "'", "mdash": "—", "ndash": "–", "hellip": "…", "rsquo": "’", "lsquo": "‘",
    "rdquo": "”", "ldquo": "“", "middot": "·",
  ]

  private static func decodeEntities(_ value: String) -> String {
    guard value.contains("&") else { return value }
    var result = ""
    var rest = Substring(value)
    while let ampersand = rest.firstIndex(of: "&") {
      result += rest[..<ampersand]
      let tail = rest[rest.index(after: ampersand)...]
      guard let semicolon = tail.prefix(10).firstIndex(of: ";") else {
        result += "&"
        rest = tail
        continue
      }
      let name = String(tail[..<semicolon])
      if let replacement = namedEntities[name.lowercased()] ?? numericEntity(name) {
        result += replacement
        rest = tail[tail.index(after: semicolon)...]
      } else {
        result += "&"
        rest = tail
      }
    }
    return result + rest
  }

  private static func numericEntity(_ name: String) -> String? {
    guard name.hasPrefix("#") else { return nil }
    let digits = name.dropFirst()
    let value =
      digits.first.map { $0 == "x" || $0 == "X" } == true
      ? UInt32(digits.dropFirst(), radix: 16) : UInt32(digits)
    return value.flatMap(Unicode.Scalar.init).map { String(Character($0)) }
  }
}
