import Foundation
import PigeonFFI

/// Read receipts, on by default and reciprocal per chat: with them off this
/// device neither sends them nor shows the ones it receives.
extension SessionManager {
  func showsReadReceipts(_ conversation: ConversationID) -> Bool {
    !conversationSettings[conversation].readReceiptsOff
  }

  func setReadReceipts(_ enabled: Bool, for conversation: ConversationID) {
    conversationSettings.setReadReceipts(enabled, conversation)
    if !enabled {
      readReceiptFlushes[conversation]?.cancel()
      readReceiptFlushes[conversation] = nil
      switch conversation {
      case .direct(let id): directReadReceipts[id] = nil
      case .group(let id): groupReadReceipts[id] = nil
      }
    }
    persist()
  }

  /// Marks an on-screen chat read and queues a receipt for the incoming
  /// messages that became visible since it was last read.
  func markDisplayed(_ conversation: ConversationID) {
    let readThrough = conversationSettings[conversation].lastReadAt
    markRead(conversation)
    guard showsReadReceipts(conversation) else { return }
    switch conversation {
    case .direct(let id):
      queueDirectReadReceipts(contactID: id, after: readThrough)
    case .group(let id):
      queueGroupReadReceipts(groupID: id, after: readThrough)
    }
    scheduleReadReceiptFlush(conversation)
  }

  private func queueDirectReadReceipts(contactID: Data, after readThrough: Date?) {
    guard let contact = contacts.first(where: { $0.id == contactID }),
      contact.requestState == .none
    else { return }
    let ids = conversationStore.messages(for: contactID)
      .filter { message in
        !message.mine && !message.system && !message.deletedForEveryone
          && readThrough.map { message.date > $0 } ?? true
      }
      .map(\.id.uuidString)
    guard !ids.isEmpty else { return }
    directReadReceipts[contactID, default: ReadReceiptBatch()].add(ids)
  }

  private func queueGroupReadReceipts(groupID: Data, after readThrough: Date?) {
    let entries = groupConversations[groupID]?.messages ?? []
    let messages = entries.compactMap { entry -> DisplayedGroupMessage? in
      guard !entry.mine, case .message = entry.content, let sender = entry.sender,
        !isFromBlockedMember(entry), readThrough.map({ entry.date > $0 }) ?? true
      else { return nil }
      return DisplayedGroupMessage(sender: sender, messageID: entry.id)
    }
    guard !messages.isEmpty else { return }
    groupReadReceipts[groupID, default: ReadReceiptBatch()].add(messages)
  }

  /// Sends from a task, never inside the core transaction that recorded the
  /// messages being read.
  private func scheduleReadReceiptFlush(_ conversation: ConversationID) {
    guard readReceiptFlushes[conversation] == nil, let dueAt = readReceiptDueAt(conversation)
    else { return }
    let delay = max(0, dueAt.timeIntervalSinceNow)
    readReceiptFlushes[conversation] = Task { [weak self] in
      if delay > 0 { try? await Task.sleep(for: .seconds(delay)) }
      guard let self, !Task.isCancelled else { return }
      self.readReceiptFlushes[conversation] = nil
      self.flushReadReceipts(conversation)
    }
  }

  private func readReceiptDueAt(_ conversation: ConversationID) -> Date? {
    switch conversation {
    case .direct(let id): directReadReceipts[id]?.dueAt
    case .group(let id): groupReadReceipts[id]?.dueAt
    }
  }

  /// Receipts are best effort: one that fails to send is not retried.
  private func flushReadReceipts(_ conversation: ConversationID) {
    guard isUnlocked, isPersistenceHealthy, showsReadReceipts(conversation) else { return }
    let now = Date()
    let limit = MessageChangeRule.maximumReadReceiptIDs
    switch conversation {
    case .direct(let id):
      guard let messageIDs = directReadReceipts[id]?.take(at: now, limit: limit),
        !messageIDs.isEmpty, let contact = contacts.first(where: { $0.id == id }),
        contact.requestState == .none
      else { break }
      _ = try? sendDirectCoreApplication(
        .readReceipt(messageIDs: messageIDs), id: UUID(), to: contact)
    case .group(let id):
      guard let messages = groupReadReceipts[id]?.take(at: now, limit: limit),
        !messages.isEmpty, let group = groups.first(where: { $0.groupID == id }),
        group.isActive(for: myID)
      else { break }
      // Someone who left the group no longer reads receipts, and the core does
      // not take one for them.
      let rootKeys = memberRootKeys(in: id)
      let readable = messages.compactMap { message in
        rootKeys[message.sender].map { rootKey in
          PigeonGroupReadMessage(originalSenderIdentity: rootKey, messageID: message.messageID)
        }
      }
      guard !readable.isEmpty else { break }
      _ = try? executeCore(
        PigeonCoreCommand(
          id: "send-group-read:\(UUID().uuidString.lowercased())",
          body: .sendGroupReadReceipts(
            PigeonSendGroupReadReceipts(groupID: id, messages: readable))))
    }
    scheduleReadReceiptFlush(conversation)
  }
}
