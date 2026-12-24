import Foundation
import PigeonClientSDK

nonisolated extension GroupChatEntry: HistoryRow {
  struct Mark: Codable, Equatable {
    var date: Date?
    var delivery: GroupDeliverySummary?
    var readers: Set<Data> = []
    var editedAt: Date?
    var attachments: [AttachmentMark] = []
    var ownReaction: OwnReaction?
  }

  /// A reaction of this user that the group's relay has not returned yet.
  struct OwnReaction: Codable, Equatable {
    let member: Data
    let emoji: String?
  }

  var noteID: String { id }

  var mark: Mark? {
    let mark = Mark(
      date: date.finerThanHistory, delivery: delivery, readers: readers,
      editedAt: edits?.editedAt, attachments: AttachmentMark.of(attachments),
      ownReaction: unechoedReaction)
    return mark == Mark() ? nil : mark
  }

  mutating func take(_ mark: Mark) {
    date = mark.date ?? date
    delivery = mark.delivery
    readers = mark.readers
    if let editedAt = mark.editedAt { edits?.move(to: editedAt) }
    attachments.take(mark.attachments)
    guard let own = mark.ownReaction, content != .deletedForEveryone else { return }
    unechoedReaction = reactions[own.member] == own.emoji ? nil : own
    reactions[own.member] = own.emoji
  }

  init?(_ message: HistoryMessage, contactName _: String) {
    guard let sender = Data(hexEncoded: message.message.sender) else { return nil }
    let content: GroupChatContent
    var received: (edits: MessageEditHistory?, preview: MessageLinkPreview?, [MessageAttachment])
    let date = Date(unixMilliseconds: message.recordedAtMs)
    switch message.body {
    case .text(let text, let earlier, let reply, let preview, let image, let files):
      let target = reply?.messageId
      content = .message(text, replyToMessageID: target?.isEmpty == false ? target : nil)
      received = (
        MessageEditHistory(earlier, text: text, at: date),
        preview.map { MessageLinkPreview($0, imageAttachmentIndex: image) },
        files.map(MessageAttachment.init(received:))
      )
      if !message.mine { received.preview = received.preview?.cleanedForDisplay }
      if received.edits != nil, received.preview?.stillDescribes(text) == false {
        received.preview = nil
      }
    case .deleted:
      content = .deletedForEveryone
      received = (nil, nil, [])
    case .screenshot, .relaysShared: return nil
    }
    self.init(
      id: message.message.messageId, sender: sender, mine: message.mine, content: content)
    self.date = date
    kept = KeptRow(message: message.message)
    (edits, linkPreview, attachments) = received
    guard content != .deletedForEveryone else { return }
    for reaction in message.reactions {
      if let member = Data(hexEncoded: reaction.from) { reactions[member] = reaction.emoji }
    }
  }
}
