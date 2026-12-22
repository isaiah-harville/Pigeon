import Foundation

/// Relays this device stopped reading that may still hold mail: a contact
/// keeps depositing on a dropped relay until it applies the card update that
/// left it out. A dropped relay is read until every contact has acknowledged
/// that update and the relay has nothing left, or until the relay would have
/// expired anything still there. It also holds the relay change still owed to
/// contacts. Mirrors pigeon-client's `Directory.dropped` and
/// `Directory.pending_move`.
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

  private(set) var relays: [Relay] = []
  /// Names the newest change to the advertised relays until the card update
  /// announcing it went to every contact. Card update ids derive from it, so
  /// finishing an announcement that a failed send or a crash interrupted
  /// sends nothing twice.
  private(set) var pendingMove: UUID?

  /// Records the relays `current` leaves out of `previous`, and forgets any
  /// that `current` reads again.
  mutating func change(from previous: [URL], to current: [URL], now: Date) {
    relays.removeAll { relay in
      current.contains(relay.url) || now >= relay.droppedAt + 2 * Self.lifetime
    }
    for url in previous where !current.contains(url) && !relays.contains(where: { $0.url == url }) {
      relays.append(Relay(url: url, droppedAt: now, announced: false, awaiting: []))
    }
  }

  mutating func mapURLs(_ transform: (URL) -> URL) {
    for index in relays.indices { relays[index].url = transform(relays[index].url) }
  }

  /// The advertised relays changed, so contacts need the newest card.
  mutating func moved() {
    pendingMove = UUID()
  }

  /// The newest card went to every contact under `ids`. It replaces any
  /// earlier announcement, since it leaves out every dropped relay.
  mutating func announced(_ ids: Set<String>) {
    for index in relays.indices {
      relays[index].announced = true
      relays[index].awaiting = ids
    }
    pendingMove = nil
  }

  /// Notes a delivery receipt. Returns whether it was for a card update.
  mutating func delivered(_ id: String) -> Bool {
    var found = false
    for index in relays.indices where relays[index].awaiting.remove(id) != nil {
      found = true
    }
    return found
  }

  /// The dropped relays still worth reading.
  func reading(now: Date) -> [URL] {
    relays.filter { $0.drainedAt == nil && now < $0.droppedAt + Self.lifetime }.map(\.url)
  }

  /// The dropped relays that may still have attachments. A contact can store
  /// one until the relay stops being read, and the relay keeps it as long as
  /// an envelope.
  func holdingAttachments(now: Date) -> [URL] {
    relays.filter { now < $0.droppedAt + 2 * Self.lifetime }.map(\.url)
  }

  /// `url` had nothing left for this mailbox. Returns whether to stop reading
  /// it, which it records if so: every contact has the card that leaves it out,
  /// or it is past its lifetime, or it is not a dropped relay.
  mutating func drained(_ url: URL, now: Date) -> Bool {
    guard let index = relays.firstIndex(where: { $0.url == url }) else { return true }
    let relay = relays[index]
    guard relay.drainedAt == nil else { return true }
    let done =
      now >= relay.droppedAt + Self.lifetime || (relay.announced && relay.awaiting.isEmpty)
    if done { relays[index].drainedAt = now }
    return done
  }
}
