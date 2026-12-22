import Foundation

extension RelayTransport {
  /// How long a dropped relay must stay quiet before it is checked as empty.
  /// The relay sends a subscriber its whole backlog at once.
  static let drainQuiet: Duration = .seconds(3)

  /// Whether a subscription has had nothing for a quiet spell. An envelope
  /// this device did not acknowledge is still on the relay.
  static func looksEmpty(
    lastEnvelope: ContinuousClock.Instant, unacknowledged: Int, now: ContinuousClock.Instant
  ) -> Bool {
    unacknowledged == 0 && now - lastEnvelope >= drainQuiet
  }

  /// Starts counting a fresh subscription's envelopes. Only a subscription
  /// that reads this mailbox can find a dropped relay empty.
  func startDrainWatch(_ url: URL, _ connection: Connection) -> Task<Void, Never>? {
    connection.lastEnvelope = .now
    connection.unacknowledged = 0
    guard connection.authenticate else { return nil }
    return Task { [weak self] in await self?.watchDrain(url, connection) }
  }

  /// Reads a dropped relay until it looks empty and `onDrained` says no
  /// contact can still deposit there, then stops reading it.
  func watchDrain(_ url: URL, _ connection: Connection) async {
    while !Task.isCancelled {
      try? await Task.sleep(for: Self.drainQuiet)
      guard !Task.isCancelled, connections[url] === connection else { return }
      guard drainingRelays.contains(url),
        Self.looksEmpty(
          lastEnvelope: connection.lastEnvelope, unacknowledged: connection.unacknowledged,
          now: .now),
        onDrained?(url) == true
      else { continue }
      reconfigure(myRelays, draining: drainingRelays.filter { $0 != url })
      return
    }
  }
}
