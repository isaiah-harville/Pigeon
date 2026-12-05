import Foundation
import PigeonFFI

struct GroupConversation: Identifiable, Equatable, Codable {
  static let maximumProcessedEventIDs = 2_048

  let id: Data
  var messages: [GroupChatEntry] = []
  private(set) var processedEventIDs: [String] = []
  /// Entries up to this moment were cleared on this device and stay hidden.
  private(set) var clearedThrough: Date?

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
}

enum GroupChatContent: Equatable, Codable {
  case message(String, replyToMessageID: String?)
  case status(GroupStatusEvent)
  case securityWarning(code: UInt32, evidenceID: Data)
  /// A message this device deleted. The entry stays so later reactions and
  /// delivery updates for it still find their target.
  case deleted
}

enum GroupStatusEvent: Equatable, Codable {
  case created(owner: Data)
  case memberAdded(actor: Data, subject: Data)
  case memberRemoved(actor: Data, subject: Data)
  case memberLeft(actor: Data, subject: Data)
  case adminPromoted(actor: Data, subject: Data)
  case adminDemoted(actor: Data, subject: Data)
  case nameChanged(actor: Data, name: String)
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

enum GroupEventReductionError: Error, Equatable {
  case invalidMessageID
  case invalidMessageBody
  case missingTargetMessage
  case unsupportedEvent
}
