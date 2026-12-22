import Foundation
import PigeonFFI

struct GroupConversation: Identifiable, Equatable, Codable {
  static let maximumProcessedEventIDs = 2_048

  let id: Data
  var messages: [GroupChatEntry] = []
  private(set) var processedEventIDs: [String] = []
  /// Entries up to this moment were cleared on this device and stay hidden.
  private(set) var clearedThrough: Date?
  private(set) var formerRelays: FormerRelays?

  struct FormerRelays: Equatable, Codable {
    var urls: [String]
  }

  mutating func rememberFormerRelay(_ url: String) {
    var urls = formerRelays?.urls ?? []
    guard !urls.contains(url) else { return }
    urls.append(url)
    formerRelays = FormerRelays(urls: urls)
  }

  var visibleMessages: [GroupChatEntry] {
    guard let clearedThrough else { return messages }
    return messages.filter { $0.date > clearedThrough }
  }

  /// Blanks every message and hides every entry up to `date`. Entries stay as
  /// tombstones because later reactions and receipts name them.
  mutating func clearHistory(through date: Date) {
    for index in messages.indices {
      if case .message = messages[index].content { messages[index].content = .deleted }
      messages[index].reactions = [:]
      messages[index].attachments = []
    }
    clearedThrough = date
  }

  mutating func markProcessed(_ eventID: String) {
    processedEventIDs.append(eventID)
    if processedEventIDs.count > Self.maximumProcessedEventIDs {
      processedEventIDs.removeFirst(processedEventIDs.count - Self.maximumProcessedEventIDs)
    }
  }

  func hasProcessed(_ eventID: String) -> Bool {
    processedEventIDs.contains(eventID)
  }
}

struct GroupChatEntry: Identifiable, Equatable, Codable {
  let id: String
  let senderIdentity: Data?
  let mine: Bool
  var content: GroupChatContent
  let epoch: UInt64
  var date = Date()
  var delivery: GroupDeliverySummary?
  var reactions: [Data: String] = [:]
  var linkPreview: PigeonLinkPreview?
  var edits: MessageEditHistory?
  /// Members who reported displaying this message. Kept only for this device's
  /// own messages.
  var readers: Set<Data> = []
  var attachments: [MessageAttachment] = []

  init(
    id: String, senderIdentity: Data?, mine: Bool, content: GroupChatContent, epoch: UInt64
  ) {
    self.id = id
    self.senderIdentity = senderIdentity
    self.mine = mine
    self.content = content
    self.epoch = epoch
  }

  // Missing fields decode to defaults so history stored by earlier versions still loads.
  private enum CodingKeys: String, CodingKey {
    case id, senderIdentity, mine, content, epoch, date, delivery, reactions, linkPreview
    case edits, readers, attachments
  }

  init(from decoder: Decoder) throws {
    let values = try decoder.container(keyedBy: CodingKeys.self)
    id = try values.decode(String.self, forKey: .id)
    senderIdentity = try values.decodeIfPresent(Data.self, forKey: .senderIdentity)
    mine = try values.decode(Bool.self, forKey: .mine)
    content = try values.decode(GroupChatContent.self, forKey: .content)
    epoch = try values.decode(UInt64.self, forKey: .epoch)
    date = try values.decode(Date.self, forKey: .date)
    delivery = try values.decodeIfPresent(GroupDeliverySummary.self, forKey: .delivery)
    reactions = try values.decode([Data: String].self, forKey: .reactions)
    linkPreview = try values.decodeIfPresent(PigeonLinkPreview.self, forKey: .linkPreview)
    edits = try values.decodeIfPresent(MessageEditHistory.self, forKey: .edits)
    readers = try values.decodeIfPresent(Set<Data>.self, forKey: .readers) ?? []
    attachments =
      try values.decodeIfPresent([MessageAttachment].self, forKey: .attachments) ?? []
  }
}

enum GroupChatContent: Equatable, Codable {
  case message(String, replyToMessageID: String?)
  case status(GroupStatusEvent)
  case securityWarning(code: UInt32, evidenceID: Data)
  /// A message this device deleted. The entry stays so later reactions and
  /// delivery updates for it still find their target.
  case deleted
  /// A message its sender deleted for everyone. Its text, earlier versions,
  /// and reactions are gone.
  case deletedForEveryone
}

enum GroupStatusEvent: Equatable, Codable {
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
  case inviteeNotAdded(subject: Data, reason: String)
}

struct GroupDeliverySummary: Equatable, Codable {
  let state: GroupDeliveryStatus
  let deliveredCount: UInt32
  let intendedCount: UInt32
}

enum GroupDeliveryStatus: String, Equatable, Codable {
  case sending
  case sent
  case deliveredTo = "delivered_to"
  case delivered
  case failed
  case expired
}
