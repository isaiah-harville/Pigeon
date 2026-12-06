import Foundation

/// One photo or video in a chat's Photos viewer.
struct ChatPhoto: Identifiable, Equatable {
  let attachment: MessageAttachment
  let location: AttachmentLocation
  /// The history id of the message it came in, for jumping to it.
  let messageID: String
  let senderIdentity: Data?
  let mine: Bool
  let date: Date

  var id: String { attachment.id }
}

/// Every photo and video in a chat, newest first. Within one message they
/// keep the order they were sent in.
enum ChatPhotos {
  static func direct(_ messages: [ChatMessage], contactID: Data) -> [ChatPhoto] {
    newestFirst(
      messages.map { message in
        message.attachments.filter { $0.kind != .file }.map { attachment in
          ChatPhoto(
            attachment: attachment,
            location: .direct(contactID: contactID, messageID: message.id),
            messageID: message.id.uuidString, senderIdentity: message.mine ? nil : contactID,
            mine: message.mine, date: message.date)
        }
      })
  }

  static func group(_ entries: [GroupChatEntry], groupID: Data) -> [ChatPhoto] {
    newestFirst(
      entries.map { entry in
        entry.attachments.filter { $0.kind != .file }.map { attachment in
          ChatPhoto(
            attachment: attachment, location: .group(groupID: groupID, entryID: entry.id),
            messageID: entry.id, senderIdentity: entry.senderIdentity, mine: entry.mine,
            date: entry.date)
        }
      })
  }

  /// Messages newest first, with a stable order for messages that share a
  /// time: the later in history comes first.
  private static func newestFirst(_ perMessage: [[ChatPhoto]]) -> [ChatPhoto] {
    perMessage.enumerated()
      .sorted { lhs, rhs in
        let left = lhs.element.first?.date ?? .distantPast
        let right = rhs.element.first?.date ?? .distantPast
        return left == right ? lhs.offset > rhs.offset : left > right
      }
      .flatMap(\.element)
  }
}
