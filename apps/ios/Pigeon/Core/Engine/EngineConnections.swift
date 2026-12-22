import Foundation
import PigeonClientSDK

/// Turns the engine's relay connections on and off and changes its relays.
/// Those calls block, so they run off the main actor, one at a time and always
/// toward the newest thing asked for.
@MainActor
final class EngineConnections {
  struct Wanted: Equatable, Sendable {
    var isOn: Bool
    var relays: [String]
  }

  /// Called after each change, with whether the engine took it.
  var onChange: (Bool) -> Void = { _ in }

  private let engine: any MessagingClientProtocol
  private var next: Wanted?
  private var reconnectNext = false
  private var worker: Task<Void, Never>?

  init(engine: any MessagingClientProtocol) { self.engine = engine }

  func want(_ wanted: Wanted) {
    next = wanted
    work()
  }

  /// Dials every relay again, after iOS may have suspended the sockets or the
  /// network changed.
  func reconnect() {
    reconnectNext = true
    work()
  }

  /// Waits until everything asked for so far has happened.
  func settle() async { await worker?.value }

  private func work() {
    guard worker == nil else { return }
    let engine = engine
    worker = Task { [weak self] in
      while let (wanted, reconnects) = self?.takeNext() {
        let changed = await Task.detached {
          Self.apply(wanted, reconnects: reconnects, to: engine)
        }.value
        self?.onChange(changed)
      }
      self?.worker = nil
    }
  }

  private func takeNext() -> (Wanted?, Bool)? {
    guard next != nil || reconnectNext else { return nil }
    defer {
      next = nil
      reconnectNext = false
    }
    return (next, reconnectNext)
  }

  nonisolated private static func apply(
    _ wanted: Wanted?, reconnects: Bool, to engine: any MessagingClientProtocol
  ) -> Bool {
    do {
      if let wanted {
        if !wanted.isOn, engine.isStarted() { engine.stop() }
        if try engine.relays() != wanted.relays { try engine.setRelays(relays: wanted.relays) }
        if wanted.isOn, !engine.isStarted() {
          try engine.start()
          return true
        }
      }
      if reconnects, engine.isStarted() { try engine.reconnect() }
      return true
    } catch {
      return false
    }
  }
}
