import CryptoKit
import Foundation

/// Records what a contact sent. Each event is saved before this returns, so a
/// failed save throws and the event is handed over again. Recording an event
/// twice changes nothing.
extension SessionManager {
  static func screenshotNotice(mine: Bool, contactName: String) -> String {
    mine ? "You reported a screenshot" : "\(contactName) reported a screenshot"
  }

  /// Longest reply snippet we keep from a peer. The sender already truncates to
  /// a preview length, but a modified peer can send anything; clamp on receipt
  /// so a hostile snippet can't bloat storage or distort layout.
  private static let maxReplySnippet = 80

  static func clampSnippet(_ snippet: String) -> String {
    let oneLine = snippet.replacingOccurrences(of: "\n", with: " ")
    return oneLine.count > maxReplySnippet ? String(oneLine.prefix(maxReplySnippet)) : oneLine
  }

  func record(_ event: DirectChatEvent, from contact: Contact) throws {
    switch event {
    case .message(let message): try recordMessage(message, from: contact)
    case .delivered(let messageID): try recordDelivery(messageID, from: contact)
    case .reaction(let messageID, let emoji):
      guard let id = UUID(uuidString: messageID) else { return }
      applyReaction(emoji.map { String($0.prefix(8)) }, messageID: id, from: contact)
      guard isPersistenceHealthy else { throw HistoryError.saveFailed }
    case .ephemeralChanged(let enabled):
      guard contact.requestState == .none else { return }
      applyEphemeral(enabled, for: contact.id, announce: true)
      guard isPersistenceHealthy else { throw HistoryError.saveFailed }
    case .screenshotNotice(let id):
      try recordSystemEvent(
        .screenshot, applicationID: id,
        text: Self.screenshotNotice(mine: false, contactName: contact.displayName), from: contact)
    case .accepted(let id):
      acceptOutgoingRequest(from: contact.id)
      try recordSystemEvent(
        .contactAccepted, applicationID: id, text: "Message request accepted", from: contact)
    case .relayRecommendation(let id, let urls):
      try recordSystemEvent(
        .relayRecommendation, applicationID: id,
        text: "\(contact.displayName) shared a relay",
        from: contact, relayURLs: RelaySettings.sanitizeSharedRelayURLs(urls))
    case .edited(let messageID, let text): try recordEdit(of: messageID, text: text, from: contact)
    case .deleted(let messageID): try recordDeletion(of: messageID, from: contact)
    case .read(let messageIDs): try recordRead(messageIDs, from: contact)
    case .typing(let isTyping):
      receiveTyping(isTyping, from: contact.id, in: .direct(contact.id))
    }
  }

  /// A relay stored something this device sent.
  func recordSent(_ messageID: String) throws {
    if let id = UUID(uuidString: messageID),
      let contactID = conversationStore.contactID(awaitingRelay: id)
    {
      conversationStore.setDelivery(.sent, messageID: id, contactID: contactID)
      guard persist() else { throw HistoryError.saveFailed }
    }
    for (groupID, conversation) in groupConversations {
      guard
        let index = conversation.messages.firstIndex(where: { entry in
          entry.id == messageID && entry.delivery?.state == .sending
        }), let delivery = conversation.messages[index].delivery
      else { continue }
      groupConversations[groupID]?.messages[index].delivery = GroupDeliverySummary(
        state: .sent, deliveredCount: delivery.deliveredCount,
        intendedCount: delivery.intendedCount)
      guard persist() else { throw HistoryError.saveFailed }
    }
  }

  private func recordDelivery(_ messageID: String, from contact: Contact) throws {
    guard let id = UUID(uuidString: messageID) else { return }
    conversationStore.setDelivery(.delivered, messageID: id, contactID: contact.id)
    guard persist() else { throw HistoryError.saveFailed }
  }

  private func recordMessage(_ incoming: IncomingDirectMessage, from contact: Contact) throws {
    let id = directHistoryID(applicationID: incoming.id, senderIdentity: contact.id)
    guard !conversationStore.contains(messageID: id, for: contact.id) else { return }
    if contact.requestState == .incoming,
      let index = contacts.firstIndex(where: { $0.id == contact.id })
    {
      contacts[index].introductionReceived = true
    }
    var message = ChatMessage(mine: false, text: incoming.text)
    message.id = id
    message.replySnippet = incoming.replySnippet.map(Self.clampSnippet)
    message.linkPreview = incoming.linkPreview?.cleanedForDisplay
    message.attachments = incoming.attachments
    message.sentAt = min(incoming.sentAt, message.date)
    guard record(message, for: contact.id) else { throw HistoryError.saveFailed }
    clearTyping(from: contact.id, in: .direct(contact.id))
    announceIncoming(
      .direct(contact.id),
      title: contact.requestState == .incoming ? "Message Request" : contact.displayName,
      body: contact.requestState == .incoming
        ? "New message request"
        : message.attachments.previewLine(text: message.text))
  }

  private func recordSystemEvent(
    _ kind: ChatSystemEvent, applicationID: String, text: String, from contact: Contact,
    relayURLs: [String] = []
  ) throws {
    let id = directHistoryID(applicationID: applicationID, senderIdentity: contact.id)
    guard !conversationStore.contains(messageID: id, for: contact.id) else { return }
    var message = ChatMessage(mine: false, text: text, system: true)
    message.id = id
    message.event = kind
    message.relayRecommendationURLs = relayURLs
    guard record(message, for: contact.id) else { throw HistoryError.saveFailed }
  }

  func directHistoryID(applicationID: String, senderIdentity: Data) -> UUID {
    if let id = UUID(uuidString: applicationID) { return id }
    var transcript = Data("pigeon.direct-history-id.v1\0".utf8)
    transcript.append(senderIdentity)
    transcript.append(Data(applicationID.utf8))
    var bytes = Array(SHA256.hash(data: transcript).prefix(16))
    bytes[6] = (bytes[6] & 0x0F) | 0x50
    bytes[8] = (bytes[8] & 0x3F) | 0x80
    return UUID(
      uuid: (
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
      ))
  }
}
