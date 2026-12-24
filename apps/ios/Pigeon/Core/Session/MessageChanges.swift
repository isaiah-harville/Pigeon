import Foundation
import PigeonClientSDK

/// The earlier texts of an edited message, oldest first.
nonisolated struct MessageEditHistory: Equatable, Codable {
  static let maximumEarlierVersions = Int(messageChangeLimits().maxKeptEditVersions)

  private(set) var earlierVersions: [String] = []
  private(set) var editedAt: Date

  init(editedAt: Date) {
    self.editedAt = editedAt
  }

  /// Keeps `previous` and drops the oldest versions past the cap.
  mutating func record(previous: String, editedAt date: Date) {
    earlierVersions.append(previous)
    if earlierVersions.count > Self.maximumEarlierVersions {
      earlierVersions.removeFirst(earlierVersions.count - Self.maximumEarlierVersions)
    }
    editedAt = date
  }

  mutating func move(to date: Date) { editedAt = date }

  static func recording(
    previous: String, editedAt date: Date, onto history: Self?
  ) -> Self {
    var updated = history ?? Self(editedAt: date)
    updated.record(previous: previous, editedAt: date)
    return updated
  }
}

/// The rule every Pigeon client shares for edits and deletes for everyone,
/// measured on this device's clock from when it received or sent the original.
nonisolated enum MessageChangeRule {
  static let maximumReadReceiptIDs = Int(messageChangeLimits().maxReadReceiptIds)

  static func allows(
    _ change: MessageChangeKind, original: OriginalMessageView, by changer: Data, at now: Date
  ) -> Bool {
    checkMessageChange(
      change: change, original: original, changer: changer, nowMs: milliseconds(now)) == .allowed
  }

  static func milliseconds(_ date: Date) -> UInt64 {
    UInt64(max(0, date.timeIntervalSince1970 * 1_000))
  }
}

extension ChatMessage {
  nonisolated static let deletedForEveryoneText = "This message was deleted"

  /// This message as the shared rule sees it. `sender` takes the same form the
  /// caller passes as the changer.
  func original(sender: Data) -> OriginalMessageView {
    OriginalMessageView(
      sender: sender, receivedAtMs: MessageChangeRule.milliseconds(date),
      deleted: deletedForEveryone, hasAttachments: false)
  }

  var isEdited: Bool { edits != nil }

  /// The line the chat list shows for this message.
  var listPreview: String {
    if deletedForEveryone { return Self.deletedForEveryoneText }
    return (mine ? "You: " : "") + attachments.previewLine(text: text)
  }

  mutating func applyEdit(_ newText: String, at date: Date) {
    edits = MessageEditHistory.recording(previous: text, editedAt: date, onto: edits)
    text = newText
    if let preview = linkPreview, !preview.stillDescribes(newText) {
      linkPreview = nil
    }
  }

  /// Drops everything the message carried. The entry stays so later changes
  /// and reactions that name it find a tombstone and are ignored.
  mutating func applyDeletionForEveryone() {
    deletedForEveryone = true
    text = ""
    edits = nil
    replySnippet = nil
    linkPreview = nil
    personalReaction = nil
    otherReactions = []
    attachments = []
  }
}
