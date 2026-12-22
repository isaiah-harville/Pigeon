// A contact name arrives in an attacker-controlled card: the identity binding proves
// who owns the key, not that the name is reasonable. Unclamped length, line breaks,
// or bidi overrides ("Alice\u{202E}…") could make one identity display as another.

import Foundation

enum DisplayName {

  /// Longest name kept. Comfortably past any real name while bounding what a
  /// single card can push into a list row or a notification.
  static let maxLength = 64

  static func sanitize(_ raw: String) -> String {
    let stripped = raw.unicodeScalars
      .filter { !isDisallowed($0) }
      .reduce(into: "") { $0.unicodeScalars.append($1) }
    let collapsed = stripped.split(whereSeparator: \.isWhitespace).joined(separator: " ")
    return String(collapsed.prefix(maxLength))
  }

  private static func isDisallowed(_ scalar: Unicode.Scalar) -> Bool {
    if scalar.properties.generalCategory == .format { return true }
    return scalar.properties.generalCategory == .control && !scalar.properties.isWhitespace
  }
}
