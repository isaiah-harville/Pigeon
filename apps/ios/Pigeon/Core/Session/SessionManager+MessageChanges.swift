import Foundation
import PigeonClientSDK

/// Edits and deletes for everyone in 1:1 chats. A 1:1 message's sender is
/// named by member id, so only the side that sent a message may change it.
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
    guard !text.isEmpty, !MessageText.isTooLong(text), canEdit(message, in: contact) else {
      return false
    }
    let sent = command { engine in
      _ = try engine.editText(
        memberId: contact.id.hexEncoded, messageId: message.wireID, text: text, id: nil)
    }
    guard sent else { return false }
    let now = Date()
    return didChange(message, in: contact) { $0.applyEdit(text, at: now) }
  }

  func deleteForEveryone(_ message: ChatMessage, in contact: Contact) -> Bool {
    guard canDeleteForEveryone(message, in: contact) else { return false }
    let sent = command { engine in
      _ = try engine.deleteForEveryone(
        memberId: contact.id.hexEncoded, messageId: message.wireID)
    }
    guard sent, didChange(message, in: contact, { $0.applyDeletionForEveryone() }) else {
      return false
    }
    pruneMedia()
    return true
  }

  /// Shows a change of this user's that the engine took.
  private func didChange(
    _ message: ChatMessage, in contact: Contact, _ apply: (inout ChatMessage) -> Void
  ) -> Bool {
    do {
      try change(
        messageID: message.id, wireID: message.wireID, contactID: contact.id, apply)
    } catch {
      return false
    }
    return persist()
  }

  /// Only a sent message can change: the other side must already hold, or be
  /// about to receive, the original. Another device's message can change once
  /// the contact knows that both are the user's.
  private func canChange(_ message: ChatMessage, in contact: Contact) -> Bool {
    guard message.mine, message.event == nil, !message.system, !message.deletedForEveryone,
      message.delivery == .sent || message.delivery == .delivered,
      let current = knownContact(contact.id), isSentHere(message) || current.id.isPersonID,
      current.requestState == .none, canSendMessage(to: current)
    else { return false }
    return true
  }

  func recordEdit(
    of applicationID: String, text: String, from contact: Contact, device: Data
  ) throws {
    let now = Date()
    guard let message = changeableDirectMessage(applicationID, from: contact, device: device),
      message.text != text,
      MessageChangeRule.allows(
        .edit(emptyText: text.isEmpty), original: original(message, in: contact),
        by: contact.id, at: now)
    else { return }
    try change(messageID: message.id, wireID: applicationID, contactID: contact.id) { message in
      message.applyEdit(text, at: now)
    }
    guard persist() else { throw HistoryError.saveFailed }
  }

  func recordDeletion(
    of applicationID: String, from contact: Contact, device: Data
  ) throws {
    guard let message = changeableDirectMessage(applicationID, from: contact, device: device),
      MessageChangeRule.allows(
        .delete, original: original(message, in: contact), by: contact.id, at: Date())
    else { return }
    try change(messageID: message.id, wireID: applicationID, contactID: contact.id) { message in
      message.applyDeletionForEveryone()
    }
    guard persist() else { throw HistoryError.saveFailed }
    pruneMedia()
  }

  /// An edit the user made on another of their devices, to a message of theirs.
  func recordOwnEdit(
    of wireID: String, text: String, by device: Data, to contact: Contact
  ) throws {
    let now = Date()
    guard let message = ownMessage(wireID, by: device, to: contact), message.text != text,
      MessageChangeRule.allows(
        .edit(emptyText: text.isEmpty), original: message.original(sender: myID), by: myID,
        at: now)
    else { return }
    try change(messageID: message.id, wireID: wireID, contactID: contact.id) { message in
      message.applyEdit(text, at: now)
    }
  }

  func recordOwnDeletion(of wireID: String, by device: Data, to contact: Contact) throws {
    guard let message = ownMessage(wireID, by: device, to: contact),
      MessageChangeRule.allows(
        .delete, original: message.original(sender: myID), by: myID, at: Date())
    else { return }
    try change(messageID: message.id, wireID: wireID, contactID: contact.id) { message in
      message.applyDeletionForEveryone()
    }
    guard persist() else { throw HistoryError.saveFailed }
    pruneMedia()
  }

  private func ownMessage(
    _ wireID: String, by device: Data, to contact: Contact
  ) -> ChatMessage? {
    changeableDirectMessage(wireID, from: contact, device: device).flatMap { $0.mine ? $0 : nil }
  }

  func recordRead(_ messageIDs: [String], from contact: Contact) throws {
    guard showsReadReceipts(.direct(contact.id)) else { return }
    let now = Date()
    var changed = false
    for case let id? in messageIDs.prefix(MessageChangeRule.maximumReadReceiptIDs).map(UUID.init) {
      guard let message = conversationStore.message(id: id, for: contact.id),
        message.mine, !message.system, message.readAt == nil
      else { continue }
      conversationStore.mutate(messageID: id, contactID: contact.id) { $0.readAt = now }
      changed = true
    }
    guard changed else { return }
    guard persist() else { throw HistoryError.saveFailed }
  }

  private func changeableDirectMessage(
    _ applicationID: String, from contact: Contact, device: Data
  ) -> ChatMessage? {
    guard let id = messageID(applicationID, in: contact, from: device),
      let message = conversationStore.message(id: id, for: contact.id), !message.system
    else { return nil }
    return message
  }

  /// The message a contact means by `wireID`. A change may come from another of
  /// their devices than the message did.
  func messageID(_ wireID: String, in contact: Contact, from device: Data) -> UUID? {
    let id = ChatMessage.historyID(applicationID: wireID, sender: device)
    if conversationStore.contains(messageID: id, for: contact.id) { return id }
    return conversationStore.messages(for: contact.id).last { $0.wireID == wireID }?.id
  }

  private func original(_ message: ChatMessage, in contact: Contact) -> OriginalMessageView {
    message.original(sender: message.mine ? myID : contact.id)
  }
}

/// Edits and deletes for everyone in groups. History names every sender by
/// member id, so the stored sender and the changer compare directly.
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
    guard !text.isEmpty, !MessageText.isTooLong(text),
      canEditGroupMessage(entry, in: groupID)
    else { throw GroupMessagingError.invalidMessage }
    guard case .message(let current, _) = entry.content, current != text else { return }
    let now = Date()
    try requireEngine().editGroupText(
      groupId: groupID.hexEncoded, messageId: entry.id, text: text, id: nil)
    try changeEntry(entry.id, in: groupID) { conversation in
      conversation.applyEdit(to: entry.id, text: text, by: myID, at: now)
    }
    guard persist() else { throw HistoryError.saveFailed }
  }

  func deleteGroupMessageForEveryone(_ entry: GroupChatEntry, in groupID: Data) throws {
    guard canDeleteGroupMessageForEveryone(entry, in: groupID) else {
      throw GroupMessagingError.invalidMessage
    }
    let now = Date()
    try requireEngine().deleteGroupMessageForEveryone(
      groupId: groupID.hexEncoded, messageId: entry.id)
    try changeEntry(entry.id, in: groupID) { conversation in
      conversation.applyDeletionForEveryone(of: entry.id, by: myID, at: now)
    }
    guard persist() else { throw HistoryError.saveFailed }
    pruneMedia()
  }

  private func canChangeGroupMessage(_ entry: GroupChatEntry, in groupID: Data) -> Bool {
    guard entry.mine, entry.sender == myID,
      let group = groups.first(where: { $0.groupID == groupID }),
      group.isActive(for: myID)
    else { return false }
    switch entry.delivery?.state {
    case .sending, .failed: return false
    default: return true
    }
  }
}
