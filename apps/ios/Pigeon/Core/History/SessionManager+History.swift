import Foundation
import PigeonClientSDK

/// The chats on screen and the client's history. History decides what a
/// message says. For one it does not hold, such as one in an ephemeral chat,
/// the app applies the client's rules to its own copy.
extension SessionManager {
  var chatNames: ChatNames {
    ChatNames(
      contacts: Dictionary(contacts.map { ($0.id, $0.displayName) }) { first, _ in first },
      devices: Dictionary(
        contacts.flatMap { contact in contact.linkedDevices.map { ($0, contact.id) } }
      ) { first, _ in first })
  }

  func show(_ contents: ChatHistory.Contents) {
    conversationStore.load(contents.direct)
    showGroups(contents)
  }

  func showGroups(_ contents: ChatHistory.Contents) {
    for id in groupConversations.keys { groupConversations[id]?.messages = [] }
    for (id, entries) in contents.groups {
      groupConversations[id, default: GroupConversation(id: id)].messages = entries
    }
    restoredNames = RestoredNames(contents)
    echoes = [:]
    for (id, entries) in contents.groups {
      for entry in entries where entry.awaitsEcho { echoes[id, default: []].insert(entry.id) }
    }
  }

  /// `message` as history holds it, or as it is when history does not. `sender`
  /// is the device that a contact wrote it on, for one just received.
  func held(
    _ message: ChatMessage, as wireID: String, with contactID: Data, from sender: Data?
  ) throws -> ChatMessage {
    let reference =
      message.kept?.message ?? .direct(wireID, from: sender ?? (message.mine ? myID : contactID))
    let name = knownContact(contactID)?.displayName ?? ""
    return try history?.held(message, as: reference, contactName: name)
      ?? message
  }

  /// Every name history may see an ephemeral chat under.
  var ephemeralChatNames: Set<Data> {
    let theirs = contacts.filter { ephemeralContactIDs.contains($0.id) }
    return ephemeralContactIDs.union(theirs.flatMap(\.linkedDevices))
  }

  /// Brings a message up to date with history after it was sent or changed.
  func adopt(messageID: UUID, contactID: Data) {
    guard let message = conversationStore.message(id: messageID, for: contactID),
      let held = try? held(message, as: message.wireID, with: contactID, from: nil), held != message
    else { return }
    conversationStore.mutate(messageID: messageID, contactID: contactID) { $0 = held }
  }

  /// Applies what a contact changed. `wireID` is the id they gave.
  func change(
    messageID: UUID, wireID: String, contactID: Data, _ apply: (inout ChatMessage) -> Void
  ) throws {
    guard let message = conversationStore.message(id: messageID, for: contactID) else { return }
    if message.kept?.message.messageId == wireID, message.kept?.differs == false {
      let held = try held(message, as: wireID, with: contactID, from: nil)
      conversationStore.mutate(messageID: messageID, contactID: contactID) { $0 = held }
    } else {
      conversationStore.changeUnheld(messageID: messageID, contactID: contactID, apply)
    }
  }

  func adoptEntry(_ entryID: String, in groupID: Data) throws {
    guard let index = groupConversations[groupID]?.messages.firstIndex(where: { $0.id == entryID }),
      let entry = groupConversations[groupID]?.messages[index]
    else { return }
    let current = try heldEntry(entry, in: groupID)
    if current != entry { groupConversations[groupID]?.messages[index] = current }
  }

  func heldEntry(_ entry: GroupChatEntry, in groupID: Data) throws -> GroupChatEntry {
    guard let sender = entry.sender, entry.isMessage, entry.kept?.differs != true else {
      return entry
    }
    return try history?.held(entry, as: .group(groupID, entry.id, from: sender), contactName: "")
      ?? entry
  }

  /// History records what this phone sent to a group once the group's relay
  /// returns it, and reports nothing then.
  func adoptEchoes() throws {
    guard !echoes.isEmpty else { return }
    var changed = false
    for (groupID, entryIDs) in echoes {
      for entryID in entryIDs {
        let before = groupConversations[groupID]?.messages.first { $0.id == entryID }
        try adoptEntry(entryID, in: groupID)
        let after = groupConversations[groupID]?.messages.first { $0.id == entryID }
        changed = changed || before != after
        if after?.awaitsEcho != true { echoes[groupID]?.remove(entryID) }
      }
      if echoes[groupID]?.isEmpty == true { echoes[groupID] = nil }
    }
    if changed { guard persist() else { throw HistoryError.saveFailed } }
  }

  /// Forgets a chat's messages for good, before the lists that name the chat.
  @discardableResult
  func clearMessages(in conversation: ConversationID) -> Bool {
    var devices: [Data] = []
    if case .direct(let id) = conversation { devices = knownContact(id)?.linkedDevices ?? [] }
    return changeHistory { try $0.clear(conversation, devices: devices) }
  }

  @discardableResult
  func deleteFromHistory(
    _ row: KeptRow, noteID: String, in conversation: ConversationID
  ) -> Bool {
    changeHistory { try $0.delete(row, noteID: noteID, in: conversation) }
  }

  private func changeHistory(_ change: (ChatHistory) throws -> Void) -> Bool {
    guard isPersistenceHealthy else { return false }
    guard let history else { return !persistence.messagesMoved }
    do {
      try change(history)
      return true
    } catch {
      return recordSaveOutcome(false)
    }
  }

  @discardableResult
  func persist() -> Bool {
    guard persistence.isAttached, isPersistenceHealthy else { return false }
    return recordSaveOutcome(saveEverything())
  }

  private func saveEverything() -> Bool {
    guard persistence.save(snapshot()) else { return false }
    guard let history else { return true }
    do {
      try history.followEphemeral(ephemeralChatNames)
      try history.save(
        direct: conversationStore.persistedConversations,
        groups: groupConversations.mapValues(\.messages))
      cloudHistory?.chatsChanged()
      return true
    } catch {
      return false
    }
  }

  /// A save that does not land leaves the sealed state behind the live one, so
  /// it must not pass silently. Warns once per run of failures.
  @discardableResult
  func recordSaveOutcome(_ saved: Bool) -> Bool {
    if saved {
      didWarnAboutSaveFailure = false
      return true
    }
    isPersistenceHealthy = false
    if !didWarnAboutSaveFailure {
      didWarnAboutSaveFailure = true
      note(.persistenceFailed)
    }
    return false
  }

  private func snapshot() -> SessionPersistence.Snapshot {
    let isMoved = history != nil
    return SessionPersistence.Snapshot(
      contacts: contacts,
      conversations: isMoved ? [:] : conversationStore.persistedConversations,
      groupConversations: isMoved
        ? groupConversations.compactMapValues(\.withoutMessages) : groupConversations,
      ephemeralContactIDs: ephemeralContactIDs,
      localChatIDs: localChatIDs,
      activeConversationIDs: activeConversationIDs,
      blockedContacts: blockedContacts,
      myName: myName,
      conversationSettings: conversationSettings,
      ownDevices: ownDevices,
      messagesMoved: isMoved)
  }
}

extension GroupChatEntry {
  var isMessage: Bool {
    switch content {
    case .message, .deletedForEveryone: true
    case .status, .securityWarning, .deleted: false
    }
  }

  var awaitsEcho: Bool {
    if unechoedReaction != nil { return true }
    guard case .message = content else { return false }
    return mine && kept == nil && !id.hasPrefix(SessionManager.localGroupEntryPrefix)
  }
}
