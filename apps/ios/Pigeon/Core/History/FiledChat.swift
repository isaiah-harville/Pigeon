import Foundation
import PigeonClientSDK

nonisolated struct NoteChanges {
  var put: [HistoryNote] = []
  var deleted: [HistoryNoteRef] = []

  var isEmpty: Bool { put.isEmpty && deleted.isEmpty }
}

/// One chat as its notes on disk describe it.
nonisolated struct FiledChat<Row: HistoryRow>: Sendable {
  private(set) var rows: [Row] = []
  /// Rows whose date alone would put them elsewhere.
  private var places: [String: Date] = [:]
  private var noted: Set<String> = []

  init() {}

  init(
    _ messages: [HistoryMessage], notes: [HistoryNote], contactName: String,
    stale: inout [HistoryNoteRef]
  ) throws {
    var held: [String: Row] = [:]
    var order: [String] = []
    for message in messages {
      guard let row = Row(message, contactName: contactName), held[row.noteID] == nil else {
        continue
      }
      held[row.noteID] = row
      order.append(row.noteID)
    }
    let decoder = JSONDecoder()
    for note in notes {
      let filed = try decoder.decode(RowNote<Row>.self, from: note.bytes)
      guard let row = filed.row(on: held[note.id]) else {
        stale.append(HistoryNoteRef(conversation: note.conversation, id: note.id))
        continue
      }
      if held.updateValue(row, forKey: note.id) == nil { order.append(note.id) }
      noted.insert(note.id)
      places[note.id] = filed.place
    }
    rows = order.enumerated()
      .compactMap { offset, id in held[id].map { (place(of: $0), offset, $0) } }
      .sorted { ($0.0, $0.1) < ($1.0, $1.1) }
      .map(\.2)
  }

  private func place(of row: Row) -> Date { places[row.noteID] ?? row.date }

  /// Takes on `current` and adds the notes that say how it differs. Rows are
  /// compared from both ends, because a change touches one or two of them.
  mutating func follow(
    _ current: [Row], in conversation: @autoclosure () -> HistoryConversation,
    notes: inout NoteChanges
  ) throws {
    let head = zip(rows, current).prefix { $0 == $1 }.count
    guard head < max(rows.count, current.count) else { return }
    let tail = zip(rows[head...].reversed(), current[head...].reversed()).prefix { $0 == $1 }.count
    let conversation = conversation()
    var gone = Set(rows[head..<(rows.count - tail)].map(\.noteID))
    var last = head > 0 ? place(of: current[head - 1]) : .distantPast
    let encoder = JSONEncoder()
    for (index, row) in current.enumerated().dropFirst(head) {
      gone.remove(row.noteID)
      let wanted = place(of: row)
      if index >= current.count - tail, wanted > last { break }
      last = wanted > last ? wanted : last.next
      places[row.noteID] = last == row.date ? nil : last
      try file(row, in: conversation, notes: &notes, with: encoder)
    }
    for id in gone {
      places[id] = nil
      unfile(id, in: conversation, notes: &notes)
    }
    rows = current
  }

  private mutating func file(
    _ row: Row, in conversation: HistoryConversation, notes: inout NoteChanges,
    with encoder: JSONEncoder
  ) throws {
    guard let note = RowNote(row, place: places[row.noteID]) else {
      unfile(row.noteID, in: conversation, notes: &notes)
      return
    }
    noted.insert(row.noteID)
    notes.put.append(
      HistoryNote(conversation: conversation, id: row.noteID, bytes: try encoder.encode(note)))
  }

  private mutating func unfile(
    _ id: String, in conversation: HistoryConversation, notes: inout NoteChanges
  ) {
    guard noted.remove(id) != nil else { return }
    notes.deleted.append(HistoryNoteRef(conversation: conversation, id: id))
  }
}

nonisolated extension Date {
  /// The next moment a `Date` can name.
  var next: Date {
    Date(timeIntervalSinceReferenceDate: timeIntervalSinceReferenceDate.nextUp)
  }

  var previous: Date {
    Date(timeIntervalSinceReferenceDate: timeIntervalSinceReferenceDate.nextDown)
  }
}

nonisolated extension Dictionary where Key == Data {
  mutating func follow<Row>(
    _ chats: [Data: [Row]], notes: inout NoteChanges, as name: (Data) -> ConversationID
  ) throws where Value == FiledChat<Row> {
    for id in Set(keys).union(chats.keys) {
      let current = chats[id] ?? []
      try self[id, default: FiledChat()].follow(
        current, in: name(id).inHistory, notes: &notes)
      if current.isEmpty { self[id] = nil }
    }
  }
}
