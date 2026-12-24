import Foundation
import PigeonClientSDK
import PigeonFFI

/// Stands in for the SDK's client in session tests. It keeps the rules the app
/// relies on, such as one introduction per request and nothing from someone
/// blocked, and does no cryptography. `TestBus` carries what it sends.
nonisolated final class FakeEngine: MessagingClientProtocol, @unchecked Sendable {
  let state: FakeClientState
  let lock = NSRecursiveLock()
  private(set) var started = false
  private(set) var isClosed = false
  var keepsHistory = false
  /// Fails every use of history, as a full disk does.
  var historyFails = false
  /// Thrown by the next command, as the engine refuses one.
  var refusal: MessagingError?
  var states: [String: RelayState] = [:]
  var groupStates: [String: GroupRelayState] = [:]
  /// What the relay holds of any attachment, or nil when it does not answer.
  var relayFile: Data?
  var historyFetches = 0
  /// What history holds of any attachment.
  var historyFile: Data?
  private(set) var reconnects = 0
  private(set) var spoolDirectories: [String] = []

  init(state: FakeClientState) { self.state = state }

  func edit<Value>(_ body: (FakeClientState) throws -> Value) throws -> Value {
    try lock.withLock {
      if isClosed { throw MessagingError.Closed }
      if state.isExported { throw MessagingError.Exported }
      if let refusal {
        self.refusal = nil
        throw refusal
      }
      return try body(state)
    }
  }

  func read<Value>(_ body: (FakeClientState) -> Value) -> Value {
    lock.withLock { body(state) }
  }

  func refused(_ message: String) -> MessagingError { .Refused(message: message) }

  func ack(id: String) throws {
    lock.withLock { state.events.removeAll { $0.id == id } }
  }

  func nextEvent() throws -> Event? {
    try recordArrivals()
    return read { $0.events.first }
  }

  func card() throws -> Data {
    try PigeonContactCard(
      rootPublicKey: Data(), name: state.name, relayURLs: state.relays
    ).encoded
  }

  func cardLink() throws -> String { "" }
  func cardQrPayload() throws -> String { "" }

  func close() {
    lock.withLock {
      started = false
      isClosed = true
    }
  }

  func isStarted() -> Bool { lock.withLock { started } }
  func listen() -> UpdateListener { SilentListener(noHandle: .init()) }
  func memberId() -> String { state.memberID }
  func name() -> String { read(\.name) }
  func relays() throws -> [String] { read(\.relays) }
  func setName(name: String) throws { try edit { $0.name = name } }
  func setRelays(relays: [String]) throws { try edit { $0.relays = relays } }
  func start() throws { try edit { _ in started = true } }
  func stop() { lock.withLock { started = false } }

  func reconnect() throws { try edit { _ in reconnects += 1 } }

  func relayStates() throws -> [RelayStatus] {
    lock.withLock {
      state.relays.map { url in
        RelayStatus(
          url: url, state: started ? states[url] ?? .online : .stopped, dropped: false)
      }
    }
  }

  func groupRelayStates() -> [String: GroupRelayState] { lock.withLock { groupStates } }

  func unregisterPush(budgetMs _: UInt32) async throws -> [String] {
    try setPushToken(token: nil)
    return []
  }

  func setPushToken(token: String?) throws { try edit { $0.pushTokens.append(token) } }
  func keysAvailable() throws {}
  func rootSeed() throws -> Data { throw refused("the host holds the seed") }
  func writeWakeSettings(dir _: String) throws {}

  func receiveSpooled(dir: String) throws -> SpoolDrain {
    lock.withLock { spoolDirectories.append(dir) }
    return SpoolDrain(applied: 0, kept: 0)
  }

  func exportState() throws -> Data {
    lock.withLock { state.isExported = true }
    return Data(state.memberID.utf8)
  }

  func cancelExport() throws { lock.withLock { state.isExported = false } }
  func isExported() throws -> Bool { read(\.isExported) }
}

/// Waits until it is cancelled. Tests read events through `TestBus.settle`.
nonisolated private final class SilentListener: UpdateListener, @unchecked Sendable {
  override func nextUpdate() async -> ClientUpdate? {
    try? await Task.sleep(for: .seconds(3_600))
    return nil
  }

  override func cancel() {}
}
