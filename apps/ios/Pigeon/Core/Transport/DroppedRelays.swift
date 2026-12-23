import Foundation

/// The relays that a version before 2.6 stopped advertising while they could
/// still hold mail, and the relay change it still owed to contacts. The import
/// gives both to the engine, which keeps its own list from then on.
nonisolated struct DroppedRelays: Codable, Equatable {
  /// pigeon-relay's default envelope lifetime (`PIGEON_RELAY_TTL_SECS`), after
  /// which it has deleted anything left for this mailbox.
  static let lifetime: TimeInterval = 30 * 24 * 3_600

  struct Relay: Codable, Equatable {
    var url: URL
    let droppedAt: Date
    /// False until the card update leaving this relay out went to every
    /// contact. Until then nothing says who may still deposit here.
    var announced: Bool
    /// Ids of the card updates whose delivery receipts are still owed.
    var awaiting: Set<String>
    /// When this device stopped reading its mailbox here. The relay is kept
    /// after that only because attachments sent earlier are still on it.
    var drainedAt: Date?
  }

  var relays: [Relay] = []
  /// Names the newest change to the advertised relays until the card update
  /// announcing it went to every contact.
  var pendingMove: UUID?

  /// The dropped relays still worth reading.
  func reading(now: Date) -> [URL] {
    relays.filter { $0.drainedAt == nil && now < $0.droppedAt + Self.lifetime }.map(\.url)
  }
}
