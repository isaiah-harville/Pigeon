import Foundation

/// When this device tells a chat it is typing: "typing" at most every 10
/// seconds while keys are pressed, and "stopped" after 5 seconds without one,
/// on send, or on leaving the chat.
nonisolated struct TypingSignal: Equatable {
  static let resendInterval: TimeInterval = 10
  static let idleTimeout: TimeInterval = 5

  private var lastSentTyping: Date?
  private var lastKeystroke: Date?

  var isTyping: Bool { lastSentTyping != nil }

  /// Returns whether "typing" goes out now.
  mutating func keystroke(at now: Date) -> Bool {
    lastKeystroke = now
    if let lastSentTyping, now.timeIntervalSince(lastSentTyping) < Self.resendInterval {
      return false
    }
    lastSentTyping = now
    return true
  }

  /// Returns whether "stopped" goes out now.
  mutating func stop() -> Bool {
    defer {
      lastSentTyping = nil
      lastKeystroke = nil
    }
    return isTyping
  }

  var idleDeadline: Date? {
    guard isTyping, let lastKeystroke else { return nil }
    return lastKeystroke.addingTimeInterval(Self.idleTimeout)
  }

  /// Returns whether "stopped" goes out because no key was pressed for a while.
  mutating func stopIfIdle(at now: Date) -> Bool {
    guard let idleDeadline, now >= idleDeadline else { return false }
    return stop()
  }
}

/// Who is typing in one chat, by this device's clock. Never stored.
nonisolated struct TypingIndicators: Equatable {
  static let visibleFor: TimeInterval = 15

  private var expiries: [Data: Date] = [:]

  mutating func apply(_ typing: Bool, from sender: Data, at now: Date) {
    expiries[sender] = typing ? now.addingTimeInterval(Self.visibleFor) : nil
  }

  mutating func clear(_ sender: Data) {
    expiries[sender] = nil
  }

  mutating func prune(at now: Date) {
    expiries = expiries.filter { $0.value > now }
  }

  func typers(at now: Date) -> [Data] {
    expiries.filter { $0.value > now }.keys.sorted { $0.lexicographicallyPrecedes($1) }
  }

  var nextExpiry: Date? { expiries.values.min() }

  var isEmpty: Bool { expiries.isEmpty }
}
