import Foundation

/// How much text one message may carry, in a 1:1 chat or a group, sent or
/// edited. The engine refuses more.
nonisolated enum MessageText {
  static let maximumBytes = 32 * 1024

  static func isTooLong(_ text: String) -> Bool {
    text.utf8.count > maximumBytes
      && text.trimmingCharacters(in: .whitespacesAndNewlines).utf8.count > maximumBytes
  }
}
