import Foundation
import PigeonClientSDK

extension SessionManager {
  static var incomingRequestLifetime: TimeInterval { 7 * 24 * 3600 }

  /// In-person verification is directional: the scanner has authenticated this
  /// contact, but the recipient has not yet authenticated the scanner.
  @discardableResult
  func beginMessageRequest(to contactID: Data) -> Bool {
    guard let index = contactIndex(contactID),
      contacts[index].requestState == .none,
      !contacts[index].introductionSent,
      !contacts[index].introductionReceived,
      conversationStore.messages(for: contactID).allSatisfy(\.isFromElsewhere)
    else { return false }
    guard
      commandEachDevice(
        of: contacts[index].id,
        { engine, device in
          try engine.makeRequest(memberId: device.memberId)
        })
    else { return false }
    contacts[index].requestState = .outgoing
    return persist()
  }

  /// Up to 2.5 the app also kept senders who opened a chat and sent nothing.
  /// The engine forgets those by itself, so only the app's copy goes.
  @discardableResult
  func purgeExpiredIncomingRequests(now: Date) -> Bool {
    let known = contacts.count
    contacts.removeAll { $0.requestState == .incoming && !$0.introductionReceived }
    let cutoff = now.addingTimeInterval(-Self.incomingRequestLifetime)
    let expiredIDs = contacts.filter { contact in
      contact.requestState == .incoming && contact.requestCreatedAt.map { $0 < cutoff } ?? true
    }.map(\.id)
    guard !expiredIDs.isEmpty || contacts.count != known else { return true }
    removeIncomingRequests(ids: expiredIDs)
    return persist()
  }

  private func removeIncomingRequests(ids: [Data]) {
    let forgotten = ids.filter { id in
      engineForgets { engine in
        for device in try devices(of: id, in: engine)
        where device.relationship == .incomingRequest {
          try engine.declineRequest(memberId: device.memberId)
        }
      }
    }
    for id in forgotten where !forgetRequest(from: id) { contacts.removeAll { $0.id == id } }
  }

  /// Forgets what this phone keeps of a request that the client has forgotten.
  func forgetRequest(from id: Data) -> Bool {
    guard forgetRequestMessages(from: id) else { return false }
    activeConversationIDs.remove(id)
    ephemeralContactIDs.remove(id)
    localChatIDs.remove(id)
    contacts.removeAll { $0.id == id }
    return true
  }

  /// Old messages from the user's other devices stay, on every device. Clearing
  /// the chat would delete them everywhere.
  private func forgetRequestMessages(from id: Data) -> Bool {
    let messages = conversationStore.messages(for: id)
    guard messages.contains(where: \.isFromElsewhere) else {
      guard clearMessages(in: .direct(id)) else { return false }
      conversationStore.clear(contactID: id)
      return true
    }
    for message in messages where !message.isFromElsewhere {
      if let kept = message.kept,
        !deleteFromHistory(kept, noteID: message.noteID, in: .direct(id))
      {
        return false
      }
      conversationStore.remove(messageID: message.id, contactID: id)
    }
    return true
  }

  func shareRelay(_ url: URL, with contact: Contact) {
    guard let current = knownContact(contact.id),
      current.requestState == .none,
      relayURLs.contains(url),
      RelaySettings.sanitizeSharedRelayURLs([url.absoluteString]) == [url.absoluteString]
    else { return }
    var event = ChatMessage(
      mine: true, text: ChatMessage.sharedRelayNotice(mine: true, contactName: ""), pending: true)
    event.system = true
    event.event = .relayRecommendation
    event.relayRecommendationURLs = [url.absoluteString]
    guard record(event, for: contact.id) else { return }
    armDeliveryDeadline(messageID: event.id, contactID: contact.id)
    transmit(event, to: current)
  }
}
