import CryptoKit
import Foundation
import PigeonClientSDK

nonisolated extension ChatMessage: HistoryRow {
  struct Mark: Codable, Equatable {
    var date: Date?
    var sentAt: Date?
    var delivery: DeliveryStatus?
    var resentAt: Date?
    var transport: TransportChannel?
    var readAt: Date?
    var editedAt: Date?
    var systemText: String?
    var attachments: [AttachmentMark] = []

    /// What a message without a note is.
    static let defaultDelivery = DeliveryStatus.sent
  }

  var noteID: String { id.uuidString }

  var mark: Mark? {
    let mark = Mark(
      date: date.finerThanHistory, sentAt: sentAt?.finerThanHistory,
      delivery: delivery == Mark.defaultDelivery ? nil : delivery, resentAt: resentAt,
      transport: transport, readAt: readAt, editedAt: edits?.editedAt,
      systemText: system ? text : nil, attachments: AttachmentMark.of(attachments))
    return mark == Mark() ? nil : mark
  }

  mutating func take(_ mark: Mark) {
    date = mark.date ?? date
    sentAt = mark.sentAt ?? sentAt
    delivery = mark.delivery ?? delivery
    resentAt = mark.resentAt
    transport = mark.transport
    readAt = mark.readAt
    if let editedAt = mark.editedAt { edits?.move(to: editedAt) }
    if system, let systemText = mark.systemText { text = systemText }
    attachments.take(mark.attachments)
  }

  init?(_ message: HistoryMessage, contactName: String) {
    guard let sender = Data(hexEncoded: message.message.sender) else { return nil }
    let kept = KeptRow(message)
    self.init(
      mine: message.mine, text: "",
      delivery: message.mine && !kept.isFromElsewhere ? Mark.defaultDelivery : nil,
      system: false)
    self.kept = kept
    id = Self.historyID(applicationID: message.message.messageId, sender: sender)
    date = Date(unixMilliseconds: message.recordedAtMs)
    if !mine, message.sentAtMs != 0 {
      sentAt = min(Date(unixMilliseconds: message.sentAtMs), date)
    }
    read(message.body, contactName: contactName)
    guard !deletedForEveryone else { return }
    personalReaction = message.reactions.first(where: \.mine)?.emoji
    otherReactions = message.reactions.filter { !$0.mine }.map { Self.clampReaction($0.emoji) }
  }

  private mutating func read(_ body: HistoryBody, contactName: String) {
    switch body {
    case .text(let current, let earlier, let reply, let preview, let image, let files):
      text = current
      edits = MessageEditHistory(earlier, text: current, at: date)
      replySnippet = reply.map { mine ? $0.quote : Self.clampSnippet($0.quote) }
      linkPreview = preview.map { MessageLinkPreview($0, imageAttachmentIndex: image) }
      if !mine { linkPreview = linkPreview?.cleanedForDisplay }
      if edits != nil, linkPreview?.stillDescribes(current) == false { linkPreview = nil }
      attachments = files.map(MessageAttachment.init(received:))
    case .deleted: deletedForEveryone = true
    case .screenshot:
      system = true
      event = .screenshot
      text = Self.screenshotNotice(mine: mine, contactName: contactName)
    case .relaysShared(let urls):
      system = true
      event = .relayRecommendation
      relayRecommendationURLs = mine ? urls : RelaySettings.sanitizeSharedRelayURLs(urls)
      text = Self.sharedRelayNotice(mine: mine, contactName: contactName)
    }
  }
}

nonisolated extension ChatMessage {
  static func screenshotNotice(mine: Bool, contactName: String) -> String {
    mine ? "You reported a screenshot" : "\(contactName) reported a screenshot"
  }

  static func sharedRelayNotice(mine: Bool, contactName: String) -> String {
    mine ? "You shared a relay" : "\(contactName) shared a relay"
  }

  /// Longest reply snippet we keep from a peer. The sender already truncates to
  /// a preview length, but a modified peer can send anything; clamp on receipt
  /// so a hostile snippet can't bloat storage or distort layout.
  private static let maxReplySnippet = 80

  static func clampSnippet(_ snippet: String) -> String {
    let oneLine = snippet.replacingOccurrences(of: "\n", with: " ")
    return oneLine.count > maxReplySnippet ? String(oneLine.prefix(maxReplySnippet)) : oneLine
  }

  static func clampReaction(_ emoji: String) -> String { String(emoji.prefix(8)) }

  static func historyID(applicationID: String, sender: Data) -> UUID {
    if let id = UUID(uuidString: applicationID) { return id }
    var transcript = Data("pigeon.direct-history-id.v1\0".utf8)
    transcript.append(sender)
    transcript.append(Data(applicationID.utf8))
    var bytes = Array(SHA256.hash(data: transcript).prefix(16))
    bytes[6] = (bytes[6] & 0x0F) | 0x50
    bytes[8] = (bytes[8] & 0x3F) | 0x80
    return NSUUID(uuidBytes: bytes) as UUID
  }

  /// The id both sides know this message by.
  var wireID: String { kept?.message.messageId ?? id.uuidString }
}
