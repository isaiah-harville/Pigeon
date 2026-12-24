import Foundation

nonisolated struct GroupConversation: Identifiable, Equatable {
  let id: Data
  var messages: [GroupChatEntry] = []
  private(set) var formerRelays: FormerRelays?

  struct FormerRelays: Equatable, Codable {
    var urls: [String]
  }

  init(id: Data) { self.id = id }

  mutating func rememberFormerRelay(_ url: String) {
    var urls = formerRelays?.urls ?? []
    guard !urls.contains(url) else { return }
    urls.append(url)
    formerRelays = FormerRelays(urls: urls)
  }

  /// This group without its messages, or nil when nothing else is known of it.
  var withoutMessages: GroupConversation? {
    guard formerRelays != nil else { return nil }
    var group = self
    group.messages = []
    return group
  }
}

/// How a store holds a group. Up to 2.6 it held the messages too.
nonisolated struct PersistedGroup: Codable {
  var group: GroupConversation
  /// Entries the user cleared, which an earlier version hid.
  private(set) var cleared: [GroupChatEntry] = []

  private enum CodingKeys: String, CodingKey {
    case id, messages, processedEventIDs, clearedThrough, formerRelays
  }

  init(_ group: GroupConversation) { self.group = group }

  init(from decoder: Decoder) throws {
    let values = try decoder.container(keyedBy: CodingKeys.self)
    group = GroupConversation(id: try values.decode(Data.self, forKey: .id))
    let formerRelays = try values.decodeIfPresent(
      GroupConversation.FormerRelays.self, forKey: .formerRelays)
    for url in formerRelays?.urls ?? [] { group.rememberFormerRelay(url) }
    let messages = try values.decode([GroupChatEntry].self, forKey: .messages)
    guard let clearedThrough = try values.decodeIfPresent(Date.self, forKey: .clearedThrough)
    else {
      group.messages = messages
      return
    }
    group.messages = messages.filter { $0.date > clearedThrough }
    cleared = messages.filter { $0.date <= clearedThrough }
  }

  /// Version 2.6 refuses a group without `processedEventIDs`.
  func encode(to encoder: Encoder) throws {
    var values = encoder.container(keyedBy: CodingKeys.self)
    try values.encode(group.id, forKey: .id)
    try values.encode(group.messages, forKey: .messages)
    try values.encode([String](), forKey: .processedEventIDs)
    try values.encodeIfPresent(group.formerRelays, forKey: .formerRelays)
  }
}

nonisolated struct GroupChatEntry: Identifiable, Equatable, Codable, Sendable {
  let id: String
  let sender: Data?
  let mine: Bool
  var content: GroupChatContent
  var date = Date()
  var delivery: GroupDeliverySummary?
  var reactions: [Data: String] = [:]
  var linkPreview: MessageLinkPreview?
  var edits: MessageEditHistory?
  /// Members who reported displaying this message. Kept only for this device's
  /// own messages.
  var readers: Set<Data> = []
  var attachments: [MessageAttachment] = []
  /// The message in history that this entry shows. It is not part of the
  /// entry's own encoding.
  var kept: KeptRow?
  var unechoedReaction: OwnReaction?

  init(id: String, sender: Data?, mine: Bool, content: GroupChatContent) {
    self.id = id
    self.sender = sender
    self.mine = mine
    self.content = content
  }

  private enum CodingKeys: String, CodingKey {
    case id, mine, content, date, delivery, reactions, linkPreview, edits, readers, attachments
    case sender = "senderIdentity"
  }

  init(from decoder: Decoder) throws {
    let values = try decoder.container(keyedBy: CodingKeys.self)
    id = try values.decode(String.self, forKey: .id)
    sender = try values.decodeIfPresent(Data.self, forKey: .sender).map(MemberID.migrated)
    mine = try values.decode(Bool.self, forKey: .mine)
    content = try values.decode(GroupChatContent.self, forKey: .content).namingMembersByID
    date = try values.decode(Date.self, forKey: .date)
    delivery = try values.decodeIfPresent(GroupDeliverySummary.self, forKey: .delivery)
    let storedReactions = try values.decode([Data: String].self, forKey: .reactions)
    reactions = Dictionary(
      storedReactions.map { (MemberID.migrated($0.key), $0.value) }
    ) { _, last in last }
    linkPreview = try values.decodeIfPresent(MessageLinkPreview.self, forKey: .linkPreview)
    edits = try values.decodeIfPresent(MessageEditHistory.self, forKey: .edits)
    let storedReaders = try values.decodeIfPresent(Set<Data>.self, forKey: .readers) ?? []
    readers = Set(storedReaders.map(MemberID.migrated))
    attachments =
      try values.decodeIfPresent([MessageAttachment].self, forKey: .attachments) ?? []
  }
}

nonisolated enum GroupChatContent: Equatable, Codable {
  case message(String, replyToMessageID: String?)
  case status(GroupStatusEvent)
  case securityWarning(code: UInt32, evidenceID: Data)
  /// A message this device deleted. The entry stays so later reactions and
  /// delivery updates for it still find their target.
  case deleted
  /// A message its sender deleted for everyone. Its text, earlier versions,
  /// and reactions are gone.
  case deletedForEveryone

  var namingMembersByID: GroupChatContent {
    guard case .status(let status) = self else { return self }
    return .status(status.namingMembersByID)
  }
}

nonisolated enum GroupStatusEvent: Equatable, Codable {
  case created(owner: Data)
  case memberAdded(actor: Data, subject: Data)
  case memberRemoved(actor: Data, subject: Data)
  case memberLeft(actor: Data, subject: Data)
  case adminPromoted(actor: Data, subject: Data)
  case adminDemoted(actor: Data, subject: Data)
  case nameChanged(actor: Data, name: String)
  /// Only in history that an earlier version saved.
  case meshChanged(actor: Data, enabled: Bool)
  case relayChanged(actor: Data, relayURL: String)
  case dissolved(actor: Data)
  /// `reason` is the client's English text. See `isAppTooOld`.
  case inviteeNotAdded(subject: Data, reason: String)
  /// A device of someone who is and stays a member.
  case deviceChanged(device: Data, joined: Bool)
  /// The group is full.
  case deviceNotAdded(device: Data)

  /// Who made the change, where one member did.
  var actor: Data? {
    switch self {
    case .created(let owner): owner
    case .memberAdded(let actor, _), .memberRemoved(let actor, _), .memberLeft(let actor, _),
      .adminPromoted(let actor, _), .adminDemoted(let actor, _), .nameChanged(let actor, _),
      .meshChanged(let actor, _), .relayChanged(let actor, _), .dissolved(let actor):
      actor
    case .inviteeNotAdded, .deviceChanged, .deviceNotAdded: nil
    }
  }

  var namingMembersByID: GroupStatusEvent {
    func id(_ stored: Data) -> Data { MemberID.migrated(stored) }
    return switch self {
    case .created(let owner): .created(owner: id(owner))
    case .memberAdded(let actor, let subject):
      .memberAdded(actor: id(actor), subject: id(subject))
    case .memberRemoved(let actor, let subject):
      .memberRemoved(actor: id(actor), subject: id(subject))
    case .memberLeft(let actor, let subject): .memberLeft(actor: id(actor), subject: id(subject))
    case .adminPromoted(let actor, let subject):
      .adminPromoted(actor: id(actor), subject: id(subject))
    case .adminDemoted(let actor, let subject):
      .adminDemoted(actor: id(actor), subject: id(subject))
    case .nameChanged(let actor, let name): .nameChanged(actor: id(actor), name: name)
    case .meshChanged(let actor, let enabled): .meshChanged(actor: id(actor), enabled: enabled)
    case .relayChanged(let actor, let url): .relayChanged(actor: id(actor), relayURL: url)
    case .dissolved(let actor): .dissolved(actor: id(actor))
    case .inviteeNotAdded(let subject, let reason):
      .inviteeNotAdded(subject: id(subject), reason: reason)
    case .deviceChanged, .deviceNotAdded: self
    }
  }
}

nonisolated struct GroupDeliverySummary: Equatable, Codable {
  let state: GroupDeliveryStatus
  let deliveredCount: UInt32
  let intendedCount: UInt32
}

nonisolated enum GroupDeliveryStatus: String, Equatable, Codable {
  case sending
  case sent
  case deliveredTo = "delivered_to"
  case delivered
  case failed
  case expired
}

nonisolated extension GroupStatusEvent {
  /// Someone could not be added because their app knows no groups that hold
  /// people. The client says so only in words.
  static func isAppTooOld(_ reason: String) -> Bool {
    reason.contains("only knows groups of single devices")
  }

  /// Whoever is still out of `group` because of an app that is too old.
  func inviteeWithOldApp(notIn group: ChatGroup) -> Data? {
    guard case .inviteeNotAdded(let subject, let reason) = self, Self.isAppTooOld(reason),
      !group.members.contains(subject)
    else { return nil }
    return subject
  }
}
