import Foundation
import PigeonClientSDK

/// The contacts whose chats history is read for.
nonisolated struct ChatNames: Equatable, Sendable {
  /// What the lines that mention a contact call them.
  var contacts: [Data: String]
  /// The contact each device of a person belongs to, by member id.
  var devices: [Data: Data]
}

/// The app's messages in the client's history, and the notes the app files
/// beside them. A row's text, edits, and reactions come from history alone.
@MainActor
final class ChatHistory {
  nonisolated struct Contents: Sendable {
    var direct: [Data: [ChatMessage]] = [:]
    var groups: [Data: [GroupChatEntry]] = [:]
    var filed = Filed()
    var people: [HistoryContact] = []
    /// See `PersonChats.persons`.
    var persons: [Data: Data] = [:]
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

  /// The chats of the app that history holds as one with another.
  func sharedChats() throws -> Set<Data> {
    try PersonChats.shared(among: Set(filed.direct.keys), in: engine)
  }

  /// Deletes a chat's messages and notes, and none of another chat that history
  /// holds as one with it. History has what a contact's `devices` wrote under
  /// their own names until it knows whose they are.
  func clear(_ conversation: ConversationID, devices: [Data]) throws {
    if case .direct(let id) = conversation,
      try PersonChats.shared(among: Set(filed.direct.keys).union([id]), in: engine).contains(id)
    {
      let rows = filed.direct[id]?.rows ?? []
      for row in rows {
        if let kept = row.kept { try delete(kept, noteID: row.noteID, in: conversation) }
      }
      try engine.changeHistoryNotes(
        put: [],
        deleted: rows.map { HistoryNoteRef(conversation: conversation.inHistory, id: $0.noteID) })
    } else {
      for name in devices.map(ConversationID.direct) + [conversation] {
        try engine.clearHistory(conversation: name.inHistory)
      }
    }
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
  /// they share again.
  static func read(from engine: any MessagingClientProtocol, names: ChatNames) throws
    -> Contents
  {
    var direct: [Data: [HistoryNote]] = [:]
    var groups: [Data: [HistoryNote]] = [:]
    for note in try engine.historyNotes() {
      switch ConversationID(note.conversation) {
      case .direct(let id): direct[id, default: []].append(note)
      case .group(let id): groups[id, default: []].append(note)
      case nil: continue
      }
    }
    var contents = Contents()
    contents.people = try engine.historyContacts()
    let chats = try PersonChats(
      of: engine, names: names, notes: direct.mapValues { Set($0.map(\.id)) })
    contents.persons = chats.persons
    for id in Set(chats.messages.keys).union(direct.keys) {
      let name = names.contacts[id] ?? chats.persons[id].flatMap { names.contacts[$0] } ?? ""
      let chat = try FiledChat<ChatMessage>(
        chats.messages[id] ?? [], notes: direct[id] ?? [], contactName: name,
        stale: &contents.filed.stale)
      contents.direct[id] = chat.rows
      contents.filed.direct[id] = chat
    }
    try readGroups(from: engine, notes: groups, into: &contents)
    return contents
  }

  private static func readGroups(
    from engine: any MessagingClientProtocol, notes: [Data: [HistoryNote]],
    into contents: inout Contents
  ) throws {
    let filed = try engine.historyConversations().compactMap { conversation -> Data? in
      guard case .group(let id) = ConversationID(conversation) else { return nil }
      return id
    }
    for id in Set(filed).union(notes.keys) {
      let messages = try engine.historyMessages(
        conversation: ConversationID.group(id).inHistory, before: nil, limit: .max)
      let chat = try FiledChat<GroupChatEntry>(
        messages, notes: notes[id] ?? [], contactName: "", stale: &contents.filed.stale)
      contents.groups[id] = chat.rows
      contents.filed.groups[id] = chat
      contents.groupNames[id] = try engine.historyGroupName(groupId: id.hexEncoded)
    }
  }
}
