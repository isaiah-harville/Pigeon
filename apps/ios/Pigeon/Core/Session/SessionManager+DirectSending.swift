import Foundation
import PigeonClientSDK

/// 1:1 messages on their way to the engine. Each goes under its own id, so
/// one handed over twice is sent once.
extension SessionManager {
  /// A message the engine will never take shows as not sent at once. Any other
  /// failure leaves it to its delivery deadline.
  func transmit(_ message: ChatMessage, to contact: Contact) {
    guard engine != nil else {
      note(.messageQueued)
      note(.coreUnavailable)
      return
    }
    var isRefused = false
    let isTaken = command { engine in
      do {
        try hand(message, to: contact, through: engine)
      } catch let error as MessagingError {
        isRefused = error.isPermanent
        throw error
      }
    }
    guard isTaken else {
      if isRefused { setDelivery(.failed, messageID: message.id, contactID: contact.id) }
      return
    }
    adopt(messageID: message.id, contactID: contact.id)
    let channel = outboundChannel(for: contact)
    if message.transport != channel {
      conversationStore.setTransport(channel, messageID: message.id, contactID: contact.id)
    }
  }

  private func hand(
    _ message: ChatMessage, to contact: Contact, through engine: any MessagingClientProtocol
  ) throws {
    let member = contact.id.hexEncoded
    let id = message.id.uuidString
    switch message.event {
    case .screenshot: _ = try engine.sendScreenshotNotice(memberId: member, id: id)
    case .relayRecommendation:
      _ = try engine.recommendRelays(
        memberId: member, relayUrls: message.relayRecommendationURLs, id: id)
    case .contactAccepted, .devices: return
    case nil where staysOutOfHistory(message, with: contact):
      guard otherOwnDevices.isEmpty else {
        throw MessagingError.Refused(message: "the user's other devices would keep it")
      }
      let attachments = try message.attachments.forEngine()
      try handAgain(message, attachments: attachments, to: contact, through: engine)
    case nil:
      _ = try engine.sendMessage(
        memberId: member, text: message.text, attachments: try message.attachments.forEngine(),
        linkPreview: message.linkPreview?.forEngine, replyQuote: message.replySnippet, id: id)
    }
  }

  /// History does not record what is sent this way. The other side's may, so a
  /// message from an ephemeral time that has ended goes without its quote.
  func handAgain(
    _ message: ChatMessage, attachments: [Attachment], to contact: Contact,
    through engine: any MessagingClientProtocol
  ) throws {
    try engine.resend(
      memberId: contact.id.hexEncoded, messageId: message.id.uuidString,
      sentAtMs: message.date.unixMilliseconds, text: message.text, attachments: attachments,
      linkPreview: message.linkPreview?.forEngine,
      replyQuote: staysOutOfHistory(message, with: contact) ? nil : message.replySnippet)
  }
}

nonisolated extension MessagingError {
  /// Whether trying the same call again would fail the same way.
  var isPermanent: Bool {
    switch self {
    case .Unknown, .Invalid, .Refused: true
    default: false
    }
  }
}

nonisolated extension MessageLinkPreview {
  var forEngine: LinkPreview {
    LinkPreview(url: url, title: title, siteName: siteName, description: description)
  }
}

nonisolated extension Array where Element == MessageAttachment {
  /// Throws while one is not on a relay yet.
  func forEngine() throws -> [Attachment] {
    try map { attachment in
      guard let pointer = attachment.pointer else { throw MediaStoreError.notFound }
      return Attachment(
        mediaType: attachment.mediaType, fileName: attachment.fileName, size: attachment.size,
        width: attachment.width, height: attachment.height,
        durationMs: attachment.durationMilliseconds, thumbnail: attachment.thumbnail,
        pointer: pointer)
    }
  }
}
