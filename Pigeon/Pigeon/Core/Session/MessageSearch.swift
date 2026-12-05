import Foundation

/// Search over the decrypted history this device already holds in memory.
/// Nothing is indexed, written, or handed to the system: no Spotlight, no
/// search history.
nonisolated enum MessageSearch {
  struct Chat {
    let id: ConversationID
    let name: String
    let messages: [Message]
  }

  struct Message {
    let id: String
    let text: String
    let date: Date
    let mine: Bool
  }

  struct Hit: Equatable, Identifiable {
    let conversation: ConversationID
    let messageID: String
    let snippet: String
    let date: Date
    let mine: Bool

    var id: String { conversation.storageKey + "/" + messageID }
  }

  struct Results: Equatable {
    var chats: [ConversationID] = []
    var hits: [Hit] = []
  }

  static let maximumHits = 200
  private static let options: String.CompareOptions = [.caseInsensitive, .diacriticInsensitive]

  /// Chats whose name matches, then messages that match, newest first.
  static func run(_ query: String, in chats: [Chat]) -> Results {
    let needle = query.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !needle.isEmpty else { return Results() }
    var results = Results()
    results.chats = chats.filter { $0.name.range(of: needle, options: options) != nil }.map(\.id)
    for chat in chats {
      for message in chat.messages {
        guard let range = message.text.range(of: needle, options: options) else { continue }
        results.hits.append(
          Hit(
            conversation: chat.id, messageID: message.id,
            snippet: snippet(message.text, around: range), date: message.date, mine: message.mine))
      }
    }
    results.hits.sort { $0.date > $1.date }
    if results.hits.count > maximumHits {
      results.hits.removeLast(results.hits.count - maximumHits)
    }
    return results
  }

  /// One line around the match, with an ellipsis where text was cut.
  static func snippet(_ text: String, around range: Range<String.Index>) -> String {
    let context = 30
    let start =
      text.index(range.lowerBound, offsetBy: -context, limitedBy: text.startIndex)
      ?? text.startIndex
    let end =
      text.index(range.upperBound, offsetBy: context, limitedBy: text.endIndex)
      ?? text.endIndex
    let body = text[start..<end].split(whereSeparator: \.isNewline).joined(separator: " ")
    return (start > text.startIndex ? "…" : "") + body + (end < text.endIndex ? "…" : "")
  }
}
