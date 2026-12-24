import Foundation

@MainActor
@Observable
final class ConversationStore {

  private(set) var conversations: [Data: [ChatMessage]] = [:]
  private(set) var persistedConversations: [Data: [ChatMessage]] = [:]

  func load(_ loaded: [Data: [ChatMessage]]) {
    conversations = loaded
    persistedConversations = loaded
  }

  /// Takes on what disk holds now. What is never saved stays where it was.
  func reload(_ loaded: [Data: [ChatMessage]]) {
    var shown = loaded
    for (id, messages) in conversations {
      let saved = Set(persistedConversations[id]?.map(\.id) ?? [])
      for message in messages where !saved.contains(message.id) {
        let next = shown[id, default: []].firstIndex { $0.date > message.date }
        shown[id, default: []].insert(message, at: next ?? shown[id, default: []].endIndex)
      }
    }
    conversations = shown
    persistedConversations = loaded
  }

  func messages(for contactID: Data) -> [ChatMessage] { conversations[contactID] ?? [] }

  func lastNonSystem(for contactID: Data) -> ChatMessage? {
    conversations[contactID]?.last { !$0.system }
  }

  func contains(messageID: UUID, for contactID: Data) -> Bool {
    conversations[contactID]?.contains { $0.id == messageID } ?? false
  }

  /// Whether this message goes to disk. What is said in an ephemeral chat
  /// never does, also after the chat stops being one.
  func isSaved(messageID: UUID, contactID: Data) -> Bool {
    persistedConversations[contactID]?.contains { $0.id == messageID } ?? false
  }

  func pending(for contactID: Data) -> [ChatMessage] {
    (conversations[contactID] ?? []).filter { $0.mine && $0.pending }
  }

  /// The chat of an outgoing message no relay is known to have.
  func contactID(awaitingRelay messageID: UUID) -> Data? {
    conversations.first { _, messages in
      messages.contains { message in
        message.id == messageID && message.mine
          && [.sending, .failed, .expired].contains(message.delivery)
      }
    }?.key
  }

  func record(_ message: ChatMessage, for contactID: Data, ephemeral: Bool) {
    conversations[contactID, default: []].append(message)
    if !ephemeral {
      persistedConversations[contactID, default: []].append(message)
    }
  }

  func remove(messageID: UUID, contactID: Data) {
    conversations[contactID]?.removeAll { $0.id == messageID }
    persistedConversations[contactID]?.removeAll { $0.id == messageID }
  }

  func clear(contactID: Data) {
    conversations[contactID] = nil
    persistedConversations[contactID] = nil
  }

  /// Files a chat under another name, in the order of its messages.
  func move(from old: Data, to new: Data) {
    Self.move(from: old, to: new, in: &conversations)
    Self.move(from: old, to: new, in: &persistedConversations)
  }

  private static func move(from old: Data, to new: Data, in map: inout [Data: [ChatMessage]]) {
    guard let moved = map.removeValue(forKey: old) else { return }
    var merged = map[new] ?? []
    let held = Set(merged.map(\.id))
    var next = 0
    for message in moved where !held.contains(message.id) {
      while next < merged.count, merged[next].date <= message.date { next += 1 }
      merged.insert(message, at: next)
      next += 1
    }
    map[new] = merged
  }

  func setDelivery(_ status: DeliveryStatus, messageID: UUID, contactID: Data) {
    mutate(messageID: messageID, contactID: contactID) { $0.delivery = status }
  }

  func failIfStillSending(messageID: UUID, contactID: Data) {
    mutate(messageID: messageID, contactID: contactID) { message in
      if message.delivery == .sending { message.delivery = .failed }
    }
  }

  func delivery(messageID: UUID, contactID: Data) -> DeliveryStatus? {
    conversations[contactID]?.first { $0.id == messageID }?.delivery
  }

  /// Marks unacknowledged outbound messages older than `retention` as `.expired`
  /// so the resend queue stays bounded. Expired messages stay in history.
  func expireStale(
    retention: TimeInterval, now: Date, where isSentHere: (ChatMessage) -> Bool
  ) -> Bool {
    var changed = false
    for contactID in Array(conversations.keys) {
      let stale = (conversations[contactID] ?? []).filter { message in
        guard message.mine, isSentHere(message), let status = message.delivery else { return false }
        return status.expired(
          age: now.timeIntervalSince(message.lastSentAt), retention: retention)
      }
      for message in stale {
        setDelivery(.expired, messageID: message.id, contactID: contactID)
        changed = true
      }
    }
    return changed
  }

  /// Restarts the delivery window, which would otherwise count from the first
  /// send and expire an old message again at once.
  func markResending(messageID: UUID, contactID: Data, now: Date) {
    mutate(messageID: messageID, contactID: contactID) { message in
      message.resentAt = now
      message.delivery = .sending
    }
  }

  func setTransport(_ channel: TransportChannel?, messageID: UUID, contactID: Data) {
    mutate(messageID: messageID, contactID: contactID) { $0.transport = channel }
  }

  func message(id: UUID, for contactID: Data) -> ChatMessage? {
    conversations[contactID]?.first { $0.id == id }
  }

  func editAttachments(
    messageID: UUID, contactID: Data, _ edit: (inout [MessageAttachment]) -> Void
  ) {
    mutate(messageID: messageID, contactID: contactID) { edit(&$0.attachments) }
  }

  /// Every attachment id a conversation still names.
  var attachmentIDs: Set<String> {
    Set(conversations.values.joined().flatMap { $0.attachments.map(\.id) })
  }

  /// Changes what a message says when history did not.
  func changeUnheld(messageID: UUID, contactID: Data, _ edit: (inout ChatMessage) -> Void) {
    mutate(messageID: messageID, contactID: contactID) { message in
      edit(&message)
      message.kept?.differs = true
    }
  }

  func mutate(messageID: UUID, contactID: Data, _ edit: (inout ChatMessage) -> Void) {
    Self.apply(edit, to: &conversations, messageID: messageID, contactID: contactID)
    Self.apply(edit, to: &persistedConversations, messageID: messageID, contactID: contactID)
  }

  private static func apply(
    _ edit: (inout ChatMessage) -> Void, to map: inout [Data: [ChatMessage]],
    messageID: UUID, contactID: Data
  ) {
    guard var messages = map[contactID],
      let index = messages.firstIndex(where: { $0.id == messageID })
    else { return }
    edit(&messages[index])
    map[contactID] = messages
  }
}
