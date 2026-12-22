import Foundation
import PigeonClientSDK

/// Edits, deletes for everyone, and read receipts in a group. Each change
/// applies only when the shared rule allows it; anything else is ignored and
/// never reaches history.
extension GroupConversation {
  @discardableResult
  mutating func applyEdit(
    to messageID: String, text: String, by editor: Data, at now: Date
  ) -> Bool {
    guard let index = messages.firstIndex(where: { $0.id == messageID }),
      case .message(let previous, let replyToMessageID) = messages[index].content,
      previous != text,
      let original = messages[index].original,
      MessageChangeRule.allows(
        .edit(emptyText: text.isEmpty), original: original, by: editor, at: now)
    else { return false }
    messages[index].edits = MessageEditHistory.recording(
      previous: previous, editedAt: now, onto: messages[index].edits)
    messages[index].content = .message(text, replyToMessageID: replyToMessageID)
    if let preview = messages[index].linkPreview, !preview.stillDescribes(text) {
      messages[index].linkPreview = nil
    }
    return true
  }

  @discardableResult
  mutating func applyDeletionForEveryone(
    of messageID: String, by deleter: Data, at now: Date
  ) -> Bool {
    guard let index = messages.firstIndex(where: { $0.id == messageID }),
      let original = messages[index].original,
      MessageChangeRule.allows(.delete, original: original, by: deleter, at: now)
    else { return false }
    messages[index].content = .deletedForEveryone
    messages[index].edits = nil
    messages[index].reactions = [:]
    messages[index].linkPreview = nil
    messages[index].attachments = []
    return true
  }

  /// Counts `reader` once on each of this device's messages it names.
  mutating func recordRead(_ messageIDs: [String], by reader: Data) {
    let named = Set(messageIDs)
    for index in messages.indices where named.contains(messages[index].id) {
      guard messages[index].mine, messages[index].sender != reader else { continue }
      messages[index].readers.insert(reader)
    }
  }

  func allows(_ change: MessageChangeKind, to messageID: String, by changer: Data, at now: Date)
    -> Bool
  {
    guard let entry = messages.first(where: { $0.id == messageID }),
      case .message = entry.content,
      let original = entry.original
    else { return false }
    return MessageChangeRule.allows(change, original: original, by: changer, at: now)
  }
}

extension GroupChatEntry {
  /// This entry as the shared rule sees it, or nil when it is not a message
  /// anyone could change.
  var original: OriginalMessageView? {
    guard let sender else { return nil }
    switch content {
    case .message, .deleted:
      return original(sender: sender, deleted: false)
    case .deletedForEveryone:
      return original(sender: sender, deleted: true)
    case .status, .securityWarning:
      return nil
    }
  }
  private func original(sender: Data, deleted: Bool) -> OriginalMessageView {
    OriginalMessageView(
      sender: sender, receivedAtMs: MessageChangeRule.milliseconds(date), deleted: deleted,
      hasAttachments: false)
  }
}
