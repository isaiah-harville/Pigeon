import Foundation
import PigeonClientSDK

/// The message in the client's history that a row on screen shows.
nonisolated struct KeptRow: Equatable {
  let message: HistoryMessageRef
  /// Another device of the user's sent or received it.
  var isFromElsewhere = false
  /// The row says something history does not, so its note holds all of it.
  var differs = false
}

/// A line of a chat: what history holds of it, and what only this phone knows.
nonisolated protocol HistoryRow: Equatable, Codable, Sendable {
  associatedtype Mark: Codable, Equatable, Sendable

  var noteID: String { get }
  var date: Date { get set }
  var kept: KeptRow? { get set }
  var attachments: [MessageAttachment] { get }
  /// What history cannot say about this row. Nil when that is nothing.
  var mark: Mark? { get }

  /// Nil for something this app does not show in such a chat.
  init?(_ message: HistoryMessage, contactName: String)
  mutating func take(_ mark: Mark)
}

/// What the app files beside a chat for one row.
nonisolated struct RowNote<Row: HistoryRow>: Codable, Equatable {
  /// The whole row, when history does not hold it or says something else.
  var row: Row?
  var mark: Row.Mark?
  /// Where the row stands, when its date alone would put it elsewhere.
  var place: Date?
  var differs = false

  init?(_ row: Row, place: Date?) {
    let isWhole = row.kept.map(\.differs) ?? true
    self.row = isWhole ? row : nil
    self.mark = isWhole ? nil : row.mark
    self.place = place
    self.differs = row.kept?.differs == true
    if self.row == nil, mark == nil, place == nil { return nil }
  }

  /// The row this note and history's `message` describe together. Nil when
  /// history held the message and the user has deleted it, here or elsewhere.
  func row(on message: Row?) -> Row? {
    guard var held = message else {
      guard var row, !differs else { return nil }
      row.kept = nil
      return row
    }
    if var row, differs {
      row.kept = held.kept
      row.kept?.differs = true
      return row
    }
    if let mark = mark ?? row?.mark { held.take(mark) }
    return held
  }
}

/// Whether an attachment is on this phone, and under which name.
nonisolated struct AttachmentMark: Codable, Equatable {
  let id: String
  let state: MessageAttachment.State
  let isInHistory: Bool

  init(_ attachment: MessageAttachment) {
    id = attachment.id
    state = attachment.state
    isInHistory = attachment.isInHistory
  }

  init(from decoder: any Decoder) throws {
    let container = try decoder.container(keyedBy: CodingKeys.self)
    id = try container.decode(String.self, forKey: .id)
    state = try container.decode(MessageAttachment.State.self, forKey: .state)
    isInHistory = try container.decodeIfPresent(Bool.self, forKey: .isInHistory) ?? false
  }

  static func of(_ attachments: [MessageAttachment]) -> [AttachmentMark] {
    let isDefault = attachments.allSatisfy { attachment in
      attachment.state == .remote
        && attachment.pointer.map(MessageAttachment.id(ofPointer:)) == attachment.id
    }
    return isDefault ? [] : attachments.map(AttachmentMark.init)
  }
}

nonisolated extension Array where Element == MessageAttachment {
  mutating func take(_ marks: [AttachmentMark]) {
    guard marks.count == count else { return }
    for (index, mark) in marks.enumerated() {
      self[index].id = mark.id
      self[index].state = mark.state
      self[index].isInHistory = mark.isInHistory
    }
  }
}

nonisolated extension Date {
  /// History keeps times to the millisecond.
  var historyMilliseconds: Int64 { Int64((timeIntervalSince1970 * 1_000).rounded()) }

  /// This date, unless history keeps all of it.
  var finerThanHistory: Date? {
    Date(unixMilliseconds: historyMilliseconds) == self ? nil : self
  }
}

nonisolated extension MessageEditHistory {
  /// Nil when the text never changed. An edit to the same text is none.
  init?(_ earlier: [String], text: String, at date: Date) {
    var versions: [String] = []
    for version in earlier + [text] where versions.last != version { versions.append(version) }
    guard versions.count > 1 else { return nil }
    self.init(editedAt: date)
    for version in versions.dropLast() { record(previous: version, editedAt: date) }
  }
}

nonisolated extension KeptRow {
  init(_ message: HistoryMessage) {
    self.init(message: message.message, isFromElsewhere: message.origin != .thisDevice)
  }
}

nonisolated extension HistoryMessageRef {
  static let memberIDBytes = 48

  static func direct(_ id: String, from sender: Data) -> Self {
    Self(groupId: nil, sender: sender.hexEncoded, messageId: id)
  }

  static func group(_ groupID: Data, _ id: String, from sender: Data) -> Self {
    Self(groupId: groupID.hexEncoded, sender: sender.hexEncoded, messageId: id)
  }
}

nonisolated extension ConversationID {
  init?(_ conversation: HistoryConversation) {
    switch conversation {
    case .direct(.device(let member)):
      guard let id = Data(hexEncoded: member) else { return nil }
      self = .direct(id)
    case .direct(.account(let person)):
      guard let id = Data(hexEncoded: person) else { return nil }
      self = .direct(id)
    case .group(let group):
      guard let id = Data(hexEncoded: group) else { return nil }
      self = .group(id)
    }
  }

  var inHistory: HistoryConversation {
    switch self {
    case .direct(let id) where id.isPersonID:
      .direct(person: .account(accountId: id.hexEncoded))
    case .direct(let id): .direct(person: .device(memberId: id.hexEncoded))
    case .group(let id): .group(groupId: id.hexEncoded)
    }
  }
}
