import Foundation

/// The messages one chat displayed since its last read receipt. A receipt goes
/// out at most every 2 seconds and names at most `limit` messages, the newest.
nonisolated struct ReadReceiptBatch<Item: Equatable>: Equatable {
  static var interval: TimeInterval { 2 }

  private(set) var pending: [Item] = []
  private(set) var lastSentAt: Date?

  mutating func add(_ items: [Item]) {
    for item in items where !pending.contains(item) {
      pending.append(item)
    }
  }

  /// When the pending messages may go out, or nil when none are pending.
  var dueAt: Date? {
    guard !pending.isEmpty else { return nil }
    return lastSentAt?.addingTimeInterval(Self.interval) ?? .distantPast
  }

  /// The next receipt, empty when none is due at `now`. Older messages past
  /// `limit` are dropped: a receipt for a newer message implies them.
  mutating func take(at now: Date, limit: Int) -> [Item] {
    guard let dueAt, now >= dueAt else { return [] }
    let batch = Array(pending.suffix(limit))
    pending = []
    lastSentAt = now
    return batch
  }
}

/// A group message this device displayed, and the member who sent it.
nonisolated struct DisplayedGroupMessage: Equatable {
  let sender: Data
  let messageID: String
}
