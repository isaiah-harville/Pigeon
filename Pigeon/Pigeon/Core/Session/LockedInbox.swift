import Foundation

/// In-memory-only buffer for envelopes received while locked. Never written to
/// disk; the relay also retains its copies (we don't ack while locked), so
/// nothing is lost if we're killed before unlock. Bounded to blunt flooding, and
/// it tracks the once-per-locked-session "you have messages" notification so a
/// flood of deposits can't spam the user.
struct LockedInbox {

  typealias Entry = (data: Data, channel: TransportChannel)

  private static let maxBuffered = 256

  private var entries: [Entry] = []
  private var notified = false

  var isEmpty: Bool { entries.isEmpty }

  mutating func buffer(_ data: Data, channel: TransportChannel) -> Bool {
    entries.append((data, channel))
    if entries.count > Self.maxBuffered {
      entries.removeFirst(entries.count - Self.maxBuffered)
    }
    guard !notified else { return false }
    notified = true
    return true
  }

  mutating func drain() -> [Entry] {
    defer { entries.removeAll() }
    return entries
  }

  mutating func reset() {
    notified = false
  }
}
