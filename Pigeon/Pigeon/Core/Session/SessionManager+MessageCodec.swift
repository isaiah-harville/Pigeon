import Foundation

extension SessionManager {
  static func screenshotNotice(mine: Bool, contactName: String) -> String {
    mine ? "You reported a screenshot" : "\(contactName) reported a screenshot"
  }

  /// Carried inside the Olm ciphertext, which authenticates these bytes end to
  /// end, so JSON key ordering is not security-relevant. New optional fields can
  /// be added without breaking older peers' decoding.
  private struct AppMessagePayload: Codable {
    let id: UUID
    let text: String
    let replySnippet: String?
    let event: ChatSystemEvent?
    // Optional so payloads from peers that omit this field still decode.
    // swiftlint:disable:next discouraged_optional_collection
    let relayRecommendationURLs: [String]?
    let sentAt: Date?
  }

  /// Longest reply snippet we keep from a peer. The sender already truncates to
  /// a preview length, but a modified peer can send anything; clamp on receipt
  /// so a hostile snippet can't bloat storage or distort layout.
  private static let maxReplySnippet = 80

  static func encodeMessage(_ message: ChatMessage) -> Data? {
    let payload = AppMessagePayload(
      id: message.id, text: message.text, replySnippet: message.replySnippet,
      event: message.event, relayRecommendationURLs: message.relayRecommendationURLs,
      sentAt: message.date)
    return try? JSONEncoder().encode(payload)
  }

  static func decodeMessage(_ data: Data) -> ChatMessage? {
    guard let payload = try? JSONDecoder().decode(AppMessagePayload.self, from: data) else {
      return nil
    }
    var message = ChatMessage(mine: false, text: payload.text)
    message.id = payload.id
    message.replySnippet = payload.replySnippet.map(clampSnippet)
    message.event = payload.event
    message.system = payload.event != nil
    if payload.event == .relayRecommendation {
      message.relayRecommendationURLs = RelaySettings.sanitizeSharedRelayURLs(
        payload.relayRecommendationURLs ?? [])
    }
    // A message can't have been sent after it arrived; clamp a fast/skewed peer
    // clock to our arrival time so the displayed send time is never in the future.
    message.sentAt = payload.sentAt.map { min($0, message.date) }
    return message
  }

  static func clampSnippet(_ snippet: String) -> String {
    let oneLine = snippet.replacingOccurrences(of: "\n", with: " ")
    return oneLine.count > maxReplySnippet ? String(oneLine.prefix(maxReplySnippet)) : oneLine
  }
}
