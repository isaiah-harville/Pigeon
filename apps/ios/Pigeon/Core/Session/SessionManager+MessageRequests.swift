import Foundation
import PigeonFFI

extension SessionManager {
  static var incomingRequestLifetime: TimeInterval { 7 * 24 * 3600 }

  /// In-person verification is directional: the scanner has authenticated this
  /// contact, but the recipient has not yet authenticated the scanner.
  @discardableResult
  func beginMessageRequest(to contactID: Data) -> Bool {
    guard let index = contacts.firstIndex(where: { $0.id == contactID }),
      contacts[index].requestState == .none,
      !contacts[index].introductionSent,
      !contacts[index].introductionReceived,
      conversationStore.messages(for: contactID).isEmpty
    else { return false }
    do {
      try setCorePairwiseRelationship(.outgoingRequest, for: contactID)
    } catch {
      return false
    }
    contacts[index].requestState = .outgoing
    guard persist() else {
      contacts[index].requestState = .none
      return false
    }
    return true
  }

  /// Up to 2.5 the app also kept senders who opened a chat and sent nothing.
  /// The core forgets those by itself, so only the app's copy goes.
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
    let idSet = Set(ids)
    for id in ids {
      removeCorePairwiseContact(id)
      conversationStore.clear(contactID: id)
      activeConversationIDs.remove(id)
      ephemeralContactIDs.remove(id)
      localChatIDs.remove(id)
    }
    contacts.removeAll { idSet.contains($0.id) }
  }

  func shareRelay(_ url: URL, with contact: Contact) {
    guard let current = contacts.first(where: { $0.id == contact.id }),
      current.requestState == .none,
      relayURLs.contains(url),
      RelaySettings.sanitizeSharedRelayURLs([url.absoluteString]) == [url.absoluteString]
    else { return }
    var event = ChatMessage(mine: true, text: "You shared a relay", pending: true)
    event.system = true
    event.event = .relayRecommendation
    event.relayRecommendationURLs = [url.absoluteString]
    event.transientOutbox = isEphemeral(current)
    guard record(event, for: contact.id) else { return }
    armDeliveryDeadline(messageID: event.id, contactID: contact.id)
    if canUseCorePairwise(with: contact) {
      transmit(event, to: current)
    }
  }
}
