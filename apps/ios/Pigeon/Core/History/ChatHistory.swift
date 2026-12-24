import Foundation
import PigeonClientSDK

/// The app's messages in the client's history, and the notes the app files
/// beside them. A row's text, edits, and reactions come from history alone.
@MainActor
final class ChatHistory {
  nonisolated struct Contents: Sendable {
    var direct: [Data: [ChatMessage]] = [:]
    var groups: [Data: [GroupChatEntry]] = [:]
    var filed = Filed()
    var people: [HistoryContact] = []
    var groupNames: [Data: String] = [:]
  }

  /// The notes as the last save left them.
  nonisolated struct Filed: Sendable {
    var direct: [Data: FiledChat<ChatMessage>] = [:]
    var groups: [Data: FiledChat<GroupChatEntry>] = [:]
    /// Notes of messages that history no longer holds.
    var stale: [HistoryNoteRef] = []
  }

  let engine: any MessagingClientProtocol
  private var filed = Filed()
  private var ephemeral: Set<Data> = []

  init(engine: any MessagingClientProtocol) { self.engine = engine }

  /// Follows what `read` returned from here on.
  func follow(_ contents: Contents) throws {
    filed = contents.filed
    guard !filed.stale.isEmpty else { return }
    try engine.changeHistoryNotes(put: [], deleted: filed.stale)
    filed.stale = []
  }

  func message(_ message: HistoryMessageRef) throws -> HistoryMessage? {
    try engine.historyMessage(message: message)
  }

  /// `row` with what history says of `message`, or nil when it holds none.
  func held<Row: HistoryRow>(
    _ row: Row, as message: HistoryMessageRef, contactName: String
  ) throws -> Row? {
    guard let found = try self.message(message),
      var held = Row(found, contactName: contactName)
    else { return nil }
    let date = held.date
    if let mark = row.mark { held.take(mark) }
    if row.kept == nil { held.date = date }
    return held
  }

  /// Up to when the user has read a chat, on any device.
  func readUpTo(_ conversation: ConversationID) throws -> Date? {
    try engine.historyReadUpToMs(conversation: conversation.inHistory)
      .map(Date.init(unixMilliseconds:))
  }

  /// Files a note for each row that changed since the last save, all or none.
  func save(direct: [Data: [ChatMessage]], groups: [Data: [GroupChatEntry]]) throws {
    var next = filed
    var notes = NoteChanges()
    try next.direct.follow(direct, notes: &notes, as: ConversationID.direct)
    try next.groups.follow(groups, notes: &notes, as: ConversationID.group)
    if !notes.isEmpty {
      try engine.changeHistoryNotes(put: notes.put, deleted: notes.deleted)
    }
    filed = next
  }

  /// A note that holds the whole row goes first, or a crash in between would
  /// bring the message back from it.
  func delete(_ row: KeptRow, noteID: String, in conversation: ConversationID) throws {
    if row.differs {
      let note = HistoryNoteRef(conversation: conversation.inHistory, id: noteID)
      try engine.changeHistoryNotes(put: [], deleted: [note])
    }
    try engine.deleteHistoryMessage(message: row.message)
  }

  /// Deletes a chat's messages and notes.
  func clear(_ conversation: ConversationID) throws {
    try engine.clearHistory(conversation: conversation.inHistory)
    switch conversation {
    case .direct(let id): filed.direct[id] = nil
    case .group(let id): filed.groups[id] = nil
    }
  }

  func followEphemeral(_ contactIDs: Set<Data>) throws {
    if ephemeral != contactIDs { try setEphemeral(contactIDs) }
  }

  /// Says which chats history records nothing of, whatever the client has
  /// noted itself.
  func setEphemeral(_ contactIDs: Set<Data>) throws {
    try engine.setEphemeralHistoryChats(
      chats: contactIDs.map { ConversationID.direct($0).inHistory })
    ephemeral = contactIDs
  }
}

nonisolated extension ChatHistory {
  /// Reads chats of any length in one call each. Pages would read the days
  /// they share again. `names` are the contacts' names, for the lines that
  /// mention one.
  static func read(from engine: any MessagingClientProtocol, names: [Data: String]) throws
    -> Contents
  {
    var notes: [HistoryConversation: [HistoryNote]] = [:]
    for note in try engine.historyNotes() { notes[note.conversation, default: []].append(note) }
    let conversations = Set(try engine.historyConversations()).union(notes.keys)
    var contents = Contents()
    contents.people = try engine.historyContacts()
    for conversation in conversations {
      guard let id = ConversationID(conversation) else { continue }
      let messages = try engine.historyMessages(
        conversation: conversation, before: nil, limit: .max)
      let filed = notes[conversation] ?? []
      switch id {
      case .direct(let contact):
        let chat = try FiledChat<ChatMessage>(
          messages, notes: filed, contactName: names[contact] ?? "", stale: &contents.filed.stale)
        contents.direct[contact] = chat.rows
        contents.filed.direct[contact] = chat
      case .group(let group):
        let chat = try FiledChat<GroupChatEntry>(
          messages, notes: filed, contactName: "", stale: &contents.filed.stale)
        contents.groups[group] = chat.rows
        contents.filed.groups[group] = chat
        contents.groupNames[group] = try engine.historyGroupName(groupId: group.hexEncoded)
      }
    }
    return contents
  }
}
