import Foundation
import PigeonClientSDK
import PigeonFFI

/// Edits and deletes for everyone in 1:1 chats. A 1:1 message's sender is
/// named by this device's root key for its own messages and by the contact's
/// member id for theirs, so only the side that sent a message may change it.
extension SessionManager {
  func canEdit(_ message: ChatMessage, in contact: Contact) -> Bool {
    canChange(message, in: contact)
      && MessageChangeRule.allows(
        .edit(emptyText: false), original: message.original(sender: myID), by: myID, at: Date())
  }

  func canDeleteForEveryone(_ message: ChatMessage, in contact: Contact) -> Bool {
    canChange(message, in: contact)
      && MessageChangeRule.allows(
        .delete, original: message.original(sender: myID), by: myID, at: Date())
  }

  /// Returns false when the edit was not sent, and the message is unchanged.
  func edit(_ message: ChatMessage, to text: String, in contact: Contact) -> Bool {
    let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
    guard text != message.text else { return true }
    guard !text.isEmpty, canEdit(message, in: contact) else { return false }
    do {
      try sendDirectCoreApplication(
        .edit(messageID: message.id.uuidString, text: text), id: UUID(), to: contact)
    } catch {
      return false
    }
    let now = Date()
    conversationStore.mutate(messageID: message.id, contactID: contact.id) { message in
      message.applyEdit(text, at: now)
    }
    return persist()
  }

  func deleteForEveryone(_ message: ChatMessage, in contact: Contact) -> Bool {
    guard canDeleteForEveryone(message, in: contact) else { return false }
    do {
      try sendDirectCoreApplication(
        .deletion(messageID: message.id.uuidString), id: UUID(), to: contact)
    } catch {
      return false
    }
    conversationStore.mutate(messageID: message.id, contactID: contact.id) { message in
      message.applyDeletionForEveryone()
    }
    guard persist() else { return false }
    pruneMedia()
    return true
  }

  /// Only a sent message can change: the other side must already hold, or be
  /// about to receive, the original.
  private func canChange(_ message: ChatMessage, in contact: Contact) -> Bool {
    guard message.mine, message.event == nil, !message.system, !message.deletedForEveryone,
      message.delivery == .sent || message.delivery == .delivered,
      let current = contacts.first(where: { $0.id == contact.id }),
      current.requestState == .none, canSendMessage(to: current),
      canUseCorePairwise(with: current)
    else { return false }
    return true
  }

  func absorbDirectEdit(of applicationID: String, text: String, from contact: Contact) throws {
    let now = Date()
    guard let message = changeableDirectMessage(applicationID, from: contact),
      MessageChangeRule.allows(
        .edit(emptyText: text.isEmpty), original: original(message, in: contact),
        by: contact.id, at: now)
    else { return }
    conversationStore.mutate(messageID: message.id, contactID: contact.id) { message in
      message.applyEdit(text, at: now)
    }
    guard persist() else { throw PlatformError.Unavailable }
  }

  func absorbDirectDeletion(of applicationID: String, from contact: Contact) throws {
    guard let message = changeableDirectMessage(applicationID, from: contact),
      MessageChangeRule.allows(
        .delete, original: original(message, in: contact), by: contact.id, at: Date())
    else { return }
    conversationStore.mutate(messageID: message.id, contactID: contact.id) { message in
      message.applyDeletionForEveryone()
    }
    guard persist() else { throw PlatformError.Unavailable }
    pruneMedia()
  }

  func absorbDirectReadReceipt(_ messageIDs: [String], from contact: Contact) throws {
    guard showsReadReceipts(.direct(contact.id)) else { return }
    let now = Date()
    var changed = false
    for case let id? in messageIDs.prefix(MessageChangeRule.maximumReadReceiptIDs).map(UUID.init) {
      guard let message = conversationStore.message(id, contactID: contact.id),
        message.mine, !message.system, message.readAt == nil
      else { continue }
      conversationStore.mutate(messageID: id, contactID: contact.id) { $0.readAt = now }
      changed = true
    }
    guard changed else { return }
    guard persist() else { throw PlatformError.Unavailable }
  }

  private func changeableDirectMessage(
    _ applicationID: String, from contact: Contact
  ) -> ChatMessage? {
    let id = directHistoryID(applicationID: applicationID, senderIdentity: contact.id)
    guard let message = conversationStore.message(id, contactID: contact.id), !message.system
    else { return nil }
    return message
  }

  private func original(_ message: ChatMessage, in contact: Contact) -> PigeonOriginalMessage {
    message.original(sender: message.mine ? myID : contact.id)
  }
}

/// Edits and deletes for everyone in groups. MLS names every sender by root
/// key, so the stored sender and the changer compare directly.
extension SessionManager {
  func canEditGroupMessage(_ entry: GroupChatEntry, in groupID: Data) -> Bool {
    canChangeGroupMessage(entry, in: groupID)
      && groupConversations[groupID]?.allows(
        .edit(emptyText: false), to: entry.id, by: myID, at: Date()) == true
  }

  func canDeleteGroupMessageForEveryone(_ entry: GroupChatEntry, in groupID: Data) -> Bool {
    canChangeGroupMessage(entry, in: groupID)
      && groupConversations[groupID]?.allows(.delete, to: entry.id, by: myID, at: Date()) == true
  }

  func editGroupMessage(_ entry: GroupChatEntry, to text: String, in groupID: Data) throws {
    let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
    let body = Data(text.utf8)
    guard !body.isEmpty, body.count <= Self.maximumGroupMessageBytes,
      canEditGroupMessage(entry, in: groupID)
    else { throw GroupMessagingError.invalidMessage }
    guard case .message(let current, _) = entry.content, current != text else { return }
    let now = Date()
    try executeCore(
      PigeonCoreCommand(
        id: "send-group-edit:\(UUID().uuidString.lowercased())",
        body: .sendGroupEdit(
          PigeonSendGroupEdit(
            groupID: groupID, targetMessageID: entry.id, body: body,
            senderTimestampMilliseconds: Int64(MessageChangeRule.milliseconds(now))))))
    groupConversations[groupID]?.applyEdit(to: entry.id, text: text, by: myID, at: now)
    guard persist() else { throw PlatformError.Unavailable }
  }

  func deleteGroupMessageForEveryone(_ entry: GroupChatEntry, in groupID: Data) throws {
    guard canDeleteGroupMessageForEveryone(entry, in: groupID) else {
      throw GroupMessagingError.invalidMessage
    }
    let now = Date()
    try executeCore(
      PigeonCoreCommand(
        id: "send-group-deletion:\(UUID().uuidString.lowercased())",
        body: .sendGroupDeletion(
          PigeonSendGroupDeletion(
            groupID: groupID, targetMessageID: entry.id,
            senderTimestampMilliseconds: Int64(MessageChangeRule.milliseconds(now))))))
    groupConversations[groupID]?.applyDeletionForEveryone(of: entry.id, by: myID, at: now)
    guard persist() else { throw PlatformError.Unavailable }
    pruneMedia()
  }

  private func canChangeGroupMessage(_ entry: GroupChatEntry, in groupID: Data) -> Bool {
    guard entry.mine, entry.senderIdentity == myID,
      let group = groups.first(where: { $0.groupID == groupID }),
      !group.dissolved, group.memberIdentities.contains(myID)
    else { return false }
    switch entry.delivery?.state {
    case .sending, .failed: return false
    default: return true
    }
  }
}
