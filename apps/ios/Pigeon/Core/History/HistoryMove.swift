import Foundation
import PigeonClientSDK
import PigeonFFI

/// Moves the messages that a version up to 2.6 kept in the app's own store
/// into the client's history. The store keeps them until the caller saves it
/// without, so nothing here can lose any.
nonisolated struct HistoryMove: Sendable {
  let me: Data
  var direct: [Data: [ChatMessage]]
  var groups: [Data: [GroupChatEntry]]
  let cleared: [HistoryMessageRef]
  let ephemeral: Set<Data>
  let names: ChatNames

  @MainActor
  init(_ session: SessionManager) {
    me = session.myID
    direct = session.conversationStore.persistedConversations.mapValues { messages in
      messages.filter { !$0.transientOutbox }.withDistinctIDs()
    }
    groups = session.groupConversations.mapValues { $0.messages.withDistinctIDs() }
    cleared = session.persistence.clearedGroupMessages
    ephemeral = session.ephemeralContactIDs
    names = session.chatNames
  }

  /// Returns the messages as history gives them back, each one compared with
  /// the original.
  func run(on engine: any MessagingClientProtocol) throws -> ChatHistory.Contents {
    try engine.importHistory(import: try contents())
    let first = try ChatHistory.read(from: engine, names: names)
    guard !matches(first) else { return first }

    var corrected = self
    corrected.keepWhole(whereDifferentFrom: first)
    try engine.changeHistoryNotes(put: try corrected.notes(), deleted: [])
    let second = try ChatHistory.read(from: engine, names: names)
    guard matches(second) else { throw SessionPersistenceError.incompleteMove }
    return second
  }

  private func contents() throws -> HistoryImport {
    var move = self
    var messages: [ImportedMessage] = []
    var removed = cleared
    let author = me.hexEncoded
    for (contact, chat) in direct {
      let peer = contact.hexEncoded
      for (index, message) in chat.enumerated() {
        guard let imported = message.imported(me: author, peer: peer) else { continue }
        messages.append(imported)
        move.direct[contact]?[index].kept = KeptRow(message: imported.message)
      }
    }
    for (group, chat) in groups {
      let id = group.hexEncoded
      for (index, entry) in chat.enumerated() {
        if case .deleted = entry.content, let sender = entry.sender, sender.isMemberID {
          removed.append(.group(group, entry.id, from: sender))
        }
        guard let imported = entry.imported(me: me, groupID: id) else { continue }
        messages.append(imported)
        move.groups[group]?[index].kept = KeptRow(message: imported.message)
      }
    }
    return HistoryImport(
      messages: messages, removed: removed,
      ephemeral: ephemeral.map { ConversationID.direct($0).inHistory },
      notes: try move.notes())
  }

  private func notes() throws -> [HistoryNote] {
    var changes = NoteChanges()
    var filedDirect: [Data: FiledChat<ChatMessage>] = [:]
    var filedGroups: [Data: FiledChat<GroupChatEntry>] = [:]
    try filedDirect.follow(direct, notes: &changes, as: ConversationID.direct)
    try filedGroups.follow(groups, notes: &changes, as: ConversationID.group)
    return changes.put
  }

  private func matches(_ read: ChatHistory.Contents) -> Bool {
    direct.filter { !$0.value.isEmpty } == read.direct.mapValues(\.withoutHistory)
      && groups.filter { !$0.value.isEmpty } == read.groups.mapValues(\.withoutHistory)
  }

  private mutating func keepWhole(whereDifferentFrom read: ChatHistory.Contents) {
    for id in direct.keys { direct[id]?.keepWhole(whereDifferentFrom: read.direct[id] ?? []) }
    for id in groups.keys { groups[id]?.keepWhole(whereDifferentFrom: read.groups[id] ?? []) }
  }
}

nonisolated extension Array where Element: HistoryRow {
  var withoutHistory: [Element] {
    map { row in
      var row = row
      row.kept = nil
      return row
    }
  }

  mutating func keepWhole(whereDifferentFrom read: [Element]) {
    let found = Dictionary(read.map { ($0.noteID, $0) }) { first, _ in first }
    for index in indices {
      guard var held = found[self[index].noteID], let kept = held.kept else { continue }
      held.kept = nil
      self[index].kept = KeptRow(message: kept.message, differs: held != self[index])
    }
  }
}

nonisolated extension Data {
  var isMemberID: Bool { count == HistoryMessageRef.memberIDBytes }
}

nonisolated extension Array where Element == ChatMessage {
  /// History and notes name a row by its id, so a second one gets its own.
  func withDistinctIDs() -> Self {
    var seen: Set<UUID> = []
    return map { message in
      var message = message
      if !seen.insert(message.id).inserted { message.id = UUID() }
      return message
    }
  }
}

nonisolated extension Array where Element == GroupChatEntry {
  func withDistinctIDs() -> Self {
    var seen: Set<String> = []
    return map { entry in
      seen.insert(entry.id).inserted ? entry : entry.named(UUID().uuidString.lowercased())
    }
  }
}

nonisolated extension Array where Element == MessageAttachment {
  /// Throws when one was never on a relay, or its pointer no longer reads.
  func imported() throws -> [Attachment] {
    let attachments = try forEngine()
    for attachment in attachments { _ = try PigeonAttachmentPointer(encoded: attachment.pointer) }
    return attachments
  }
}

nonisolated extension ChatMessage {
  /// This message as history takes it, or nil for a line that no message
  /// carried and for one that was never sent.
  func imported(me: String, peer: String) -> ImportedMessage? {
    let body: HistoryBody
    switch event {
    case nil where system: return nil
    case nil where deletedForEveryone: body = .deleted
    case nil:
      guard let files = try? attachments.imported() else { return nil }
      body = .text(
        text: text, earlier: edits?.earlierVersions ?? [],
        reply: replySnippet.map { HistoryReply(messageId: "", quote: $0) },
        linkPreview: linkPreview?.forEngine, previewImage: linkPreview?.imageAttachmentIndex,
        attachments: files)
    case .screenshot: body = .screenshot
    case .relayRecommendation: body = .relaysShared(urls: relayRecommendationURLs)
    case .contactAccepted, .devices: return nil
    }
    let sender = mine ? me : peer
    var reactions = otherReactions.prefix(1).map { emoji in
      HistoryReaction(from: peer, mine: false, emoji: emoji)
    }
    if let personalReaction {
      reactions.append(HistoryReaction(from: me, mine: true, emoji: personalReaction))
    }
    return ImportedMessage(
      message: HistoryMessageRef(groupId: nil, sender: sender, messageId: id.uuidString),
      conversation: .direct(person: .device(memberId: peer)), mine: mine,
      recordedAtMs: date.historyMilliseconds, sentAtMs: sentAt?.historyMilliseconds ?? 0,
      body: body, reactions: reactions)
  }
}

nonisolated extension GroupChatEntry {
  func imported(me: Data, groupID: String) -> ImportedMessage? {
    guard let sender, sender.isMemberID, GroupEventReducer.isCanonicalMessageID(id),
      reactions.keys.allSatisfy(\.isMemberID)
    else { return nil }
    let body: HistoryBody
    switch content {
    case .message(let text, let replyTo):
      guard let files = try? attachments.imported() else { return nil }
      body = .text(
        text: text, earlier: edits?.earlierVersions ?? [],
        reply: replyTo.map { HistoryReply(messageId: $0, quote: "") },
        linkPreview: linkPreview?.forEngine, previewImage: linkPreview?.imageAttachmentIndex,
        attachments: files)
    case .deletedForEveryone: body = .deleted
    case .status, .securityWarning, .deleted: return nil
    }
    return ImportedMessage(
      message: HistoryMessageRef(groupId: groupID, sender: sender.hexEncoded, messageId: id),
      conversation: .group(groupId: groupID), mine: mine, recordedAtMs: date.historyMilliseconds,
      sentAtMs: 0, body: body,
      reactions: reactions.map { member, emoji in
        HistoryReaction(from: member.hexEncoded, mine: member == me, emoji: emoji)
      })
  }
}
