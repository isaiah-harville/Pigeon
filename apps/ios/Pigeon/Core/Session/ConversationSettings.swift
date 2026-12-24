import Foundation

/// Names a chat in the list: a 1:1 chat by the contact's id, or a group by its
/// group id.
nonisolated enum ConversationID: Hashable {
  case direct(Data)
  case group(Data)

  /// The key the encrypted store files settings under.
  var storageKey: String {
    switch self {
    case .direct(let id): "direct:" + id.base64EncodedString()
    case .group(let id): "group:" + id.base64EncodedString()
    }
  }

  init?(storageKey: String) {
    let parts = storageKey.split(separator: ":", maxSplits: 1).map(String.init)
    guard parts.count == 2, let id = Data(base64Encoded: parts[1]) else { return nil }
    switch parts[0] {
    case "direct": self = .direct(id)
    case "group": self = .group(id)
    default: return nil
    }
  }
}

nonisolated enum MuteDuration: CaseIterable, Identifiable {
  case oneHour
  case eightHours
  case oneWeek
  case always

  var id: Self { self }

  var title: String {
    switch self {
    case .oneHour: "For 1 Hour"
    case .eightHours: "For 8 Hours"
    case .oneWeek: "For 1 Week"
    case .always: "Always"
    }
  }

  func mutedUntil(from now: Date) -> Date {
    switch self {
    case .oneHour: now.addingTimeInterval(3_600)
    case .eightHours: now.addingTimeInterval(8 * 3_600)
    case .oneWeek: now.addingTimeInterval(7 * 24 * 3_600)
    case .always: .distantFuture
    }
  }
}

/// What this device remembers about one chat. It lives only in the encrypted
/// store and never leaves the phone.
nonisolated struct ConversationSettings: Equatable, Codable {
  /// `Date.distantFuture` means muted until the user unmutes.
  var mutedUntil: Date?
  /// Incoming messages received after this moment count as unread. Nil means
  /// nothing in the chat has been read.
  var lastReadAt: Date?
  var markedUnread = false
  var pinned = false
  /// Kept out of the main chat list until a new message arrives unmuted.
  var archived = false
  /// Read receipts are on unless turned off, and off means this device neither
  /// sends them in the chat nor shows the ones it receives.
  var readReceiptsOff = false

  func isMuted(at now: Date) -> Bool {
    guard let mutedUntil else { return false }
    return mutedUntil > now
  }

  func unreadCount(incomingDates: [Date]) -> Int {
    let unread = incomingDates.count { date in lastReadAt.map { date > $0 } ?? true }
    return markedUnread ? max(unread, 1) : unread
  }
}

/// Two chats that become one, once their contact linked the two devices.
nonisolated extension ConversationSettings {
  struct Chat {
    /// Nil when the user changed nothing and read nothing in it.
    var settings: ConversationSettings?
    var hasMessages: Bool
    var firstUnread: Date?

    var isUntouched: Bool { settings == nil && !hasMessages }
  }

  /// No unread message turns read. History knows one mark for both and may raise
  /// it later, so the chat is marked unread as well. It is muted, pinned, or
  /// without read receipts if either was. A chat that was never used has no say.
  static func merged(moving old: Chat, into new: Chat) -> Self {
    let (moved, held) = (old.settings ?? Self(), new.settings ?? Self())
    if old.isUntouched { return held }
    if new.isUntouched { return moved }
    let firstUnread = [old.firstUnread, new.firstUnread].compactMap(\.self).min()
    var merged = held
    merged.mutedUntil = [held.mutedUntil, moved.mutedUntil].compactMap(\.self).max()
    merged.markedUnread =
      held.markedUnread || moved.markedUnread || firstUnread != nil
    merged.pinned = held.pinned || moved.pinned
    merged.readReceiptsOff = held.readReceiptsOff || moved.readReceiptsOff
    merged.archived =
      switch (old.hasMessages, new.hasMessages) {
      case (true, false): moved.archived
      case (false, true): held.archived
      default: held.archived && moved.archived
      }
    merged.lastReadAt =
      firstUnread?.previous ?? [held.lastReadAt, moved.lastReadAt].compactMap(\.self).max()
    return merged
  }
}

nonisolated extension ConversationSettings {
  private enum CodingKeys: String, CodingKey {
    case mutedUntil, lastReadAt, markedUnread, pinned, archived, readReceiptsOff
  }

  init(from decoder: Decoder) throws {
    let values = try decoder.container(keyedBy: CodingKeys.self)
    mutedUntil = try values.decodeIfPresent(Date.self, forKey: .mutedUntil)
    lastReadAt = try values.decodeIfPresent(Date.self, forKey: .lastReadAt)
    markedUnread = try values.decodeIfPresent(Bool.self, forKey: .markedUnread) ?? false
    pinned = try values.decodeIfPresent(Bool.self, forKey: .pinned) ?? false
    archived = try values.decodeIfPresent(Bool.self, forKey: .archived) ?? false
    readReceiptsOff = try values.decodeIfPresent(Bool.self, forKey: .readReceiptsOff) ?? false
  }
}

/// Every chat's settings. A chat with no entry is unmuted and wholly unread.
nonisolated struct ConversationSettingsBook: Equatable {
  var entries: [ConversationID: ConversationSettings] = [:]

  subscript(id: ConversationID) -> ConversationSettings {
    entries[id] ?? ConversationSettings()
  }

  func isMuted(_ id: ConversationID, at now: Date) -> Bool {
    self[id].isMuted(at: now)
  }

  mutating func mute(_ id: ConversationID, for duration: MuteDuration, now: Date) {
    update(id) { $0.mutedUntil = duration.mutedUntil(from: now) }
  }

  mutating func unmute(_ id: ConversationID) {
    update(id) { $0.mutedUntil = nil }
  }

  /// Returns whether anything changed, so a caller saves only when needed.
  @discardableResult
  mutating func markRead(_ id: ConversationID, incomingDates: [Date], now: Date) -> Bool {
    guard self[id].unreadCount(incomingDates: incomingDates) > 0 else { return false }
    update(id) { settings in
      settings.lastReadAt = now
      settings.markedUnread = false
    }
    return true
  }

  /// The user read up to `date` on another device.
  mutating func noteRead(_ id: ConversationID, upTo date: Date) {
    guard self[id].lastReadAt.map({ $0 < date }) ?? true else { return }
    update(id) { $0.lastReadAt = date }
  }

  mutating func clearUnreadMark(_ id: ConversationID) {
    update(id) { $0.markedUnread = false }
  }

  mutating func markUnread(_ id: ConversationID) {
    update(id) { $0.markedUnread = true }
  }

  mutating func setPinned(_ pinned: Bool, _ id: ConversationID) {
    update(id) { $0.pinned = pinned }
  }

  mutating func setArchived(_ archived: Bool, _ id: ConversationID) {
    update(id) { $0.archived = archived }
  }

  mutating func setReadReceipts(_ enabled: Bool, _ id: ConversationID) {
    update(id) { $0.readReceiptsOff = !enabled }
  }

  mutating func remove(_ id: ConversationID) {
    entries[id] = nil
  }

  mutating func move(
    from old: ConversationID, to new: ConversationID, merged: ConversationSettings
  ) {
    entries[old] = nil
    update(new) { $0 = merged }
  }

  /// A group that takes another one's place is muted, pinned, archived, and
  /// without read receipts like the old one, which gives up its pin. Returns
  /// whether there was anything to keep.
  mutating func keep(from old: ConversationID, for new: ConversationID) -> Bool {
    let settings = self[old]
    let kept = ConversationSettings(
      mutedUntil: settings.mutedUntil, pinned: settings.pinned, archived: settings.archived,
      readReceiptsOff: settings.readReceiptsOff)
    guard kept != ConversationSettings() else { return false }
    entries[new] = kept
    setPinned(false, old)
    return true
  }

  /// Stores from before read markers existed have no settings at all. Every
  /// chat in them counts as read up to its newest message, so an upgrade does
  /// not flag the whole history as unread.
  mutating func seedReadMarkers(latestIncoming: [ConversationID: Date]) {
    for (id, date) in latestIncoming where entries[id]?.lastReadAt == nil {
      update(id) { $0.lastReadAt = date }
    }
  }

  private mutating func update(_ id: ConversationID, _ edit: (inout ConversationSettings) -> Void) {
    var settings = self[id]
    edit(&settings)
    entries[id] = settings == ConversationSettings() ? nil : settings
  }
}
