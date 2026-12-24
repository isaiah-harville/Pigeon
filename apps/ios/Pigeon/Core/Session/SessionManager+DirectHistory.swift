import Foundation

/// Records what a contact sent. Each event is saved before this returns, so a
/// failed save throws and the event is handed over again. Recording an event
/// twice changes nothing.
extension SessionManager {
  /// `device` is the one of the contact's that sent the event.
  func record(_ event: DirectChatEvent, from contact: Contact, device: Data) throws {
    switch event {
    case .message(let message): try recordMessage(message, from: contact, device: device)
    case .delivered(let messageID): try recordDelivery(messageID, from: contact)
    case .reaction(let messageID, let emoji):
      try recordReaction(emoji, to: messageID, from: contact, device: device)
    case .ephemeralChanged(let enabled):
      guard contact.requestState == .none else {
        try history?.setEphemeral(ephemeralContactIDs)
        return
      }
      applyEphemeral(enabled, for: contact.id, announce: true)
      guard isPersistenceHealthy else { throw HistoryError.saveFailed }
    case .screenshotNotice(let id):
      try recordSystemEvent(
        .screenshot, applicationID: id,
        text: ChatMessage.screenshotNotice(mine: false, contactName: contact.displayName),
        from: contact, device: device)
    case .accepted(let id):
      acceptOutgoingRequest(from: contact.id)
      try recordSystemEvent(
        .contactAccepted, applicationID: id, text: "Message request accepted",
        from: contact, device: device)
    case .relayRecommendation(let id, let urls):
      try recordSystemEvent(
        .relayRecommendation, applicationID: id,
        text: ChatMessage.sharedRelayNotice(mine: false, contactName: contact.displayName),
        from: contact, device: device, relayURLs: RelaySettings.sanitizeSharedRelayURLs(urls))
    case .edited(let messageID, let text):
      try recordEdit(of: messageID, text: text, from: contact, device: device)
    case .deleted(let messageID): try recordDeletion(of: messageID, from: contact, device: device)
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

  private func recordMessage(
    _ incoming: IncomingDirectMessage, from contact: Contact, device: Data
  ) throws {
    if contact.requestState == .incoming,
      let index = contactIndex(contact.id)
    {
      contacts[index].introductionReceived = true
    }
    let id = ChatMessage.historyID(applicationID: incoming.id, sender: device)
    guard !conversationStore.contains(messageID: id, for: contact.id) else {
      activeConversationIDs.insert(contact.id)
      guard persist() else { throw HistoryError.saveFailed }
      return
    }
    var message = ChatMessage(mine: false, text: incoming.text)
    message.id = id
    message.replySnippet = incoming.replySnippet.map(ChatMessage.clampSnippet)
    message.linkPreview = incoming.linkPreview?.cleanedForDisplay
    message.attachments = incoming.attachments
    message.sentAt = min(incoming.sentAt, message.date)
    message = try held(message, as: incoming.id, with: contact.id, from: device)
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
    device: Data, relayURLs: [String] = []
  ) throws {
    let id = ChatMessage.historyID(applicationID: applicationID, sender: device)
    guard !conversationStore.contains(messageID: id, for: contact.id) else { return }
    var message = ChatMessage(mine: false, text: text, system: true)
    message.id = id
    message.event = kind
    message.relayRecommendationURLs = relayURLs
    message = try held(message, as: applicationID, with: contact.id, from: device)
    guard record(message, for: contact.id) else { throw HistoryError.saveFailed }
  }
}
