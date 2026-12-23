import Foundation
import PigeonClientSDK

/// Receiving while the app is locked or not running.
protocol BackgroundReceiving: Sendable {
  /// Lets the notification extension drain, with the engine's newest relays.
  func enable(for engine: any MessagingClientProtocol) throws
  /// Hands the engine what the extension stored. The extension already acked
  /// it, so this phone has the only copy.
  func receive(into engine: any MessagingClientProtocol) throws
  /// Stops the extension. Throws, and changes nothing, while the engine cannot
  /// take everything stored.
  func disable(for engine: any MessagingClientProtocol) throws
  /// Moves waiting mail into the spool without the vault. Returns how much
  /// arrived, or nil when it could not run.
  func drain() async -> Int?
  /// Deletes the spool with everything in it.
  func erase() throws
}

struct EngineBackground: BackgroundReceiving {
  let delivery: BackgroundDelivery
  let earlierSpool: EarlierSpool?

  static var shared: EngineBackground? {
    SharedDelivery.standard.map { delivery in
      EngineBackground(delivery: delivery, earlierSpool: EarlierSpool.shared)
    }
  }

  func enable(for engine: any MessagingClientProtocol) throws {
    guard let engine = engine as? MessagingClient else { return }
    try delivery.enable(for: engine)
  }

  func receive(into engine: any MessagingClientProtocol) throws {
    guard let engine = engine as? MessagingClient else { return }
    try adoptEarlierSpool()
    guard FileManager.default.fileExists(atPath: delivery.directory.path) else { return }
    try delivery.receiveSpooled(into: engine)
  }

  func disable(for engine: any MessagingClientProtocol) throws {
    guard let engine = engine as? MessagingClient else { return }
    try adoptEarlierSpool()
    try delivery.disable(applyingTo: engine)
  }

  func drain() async -> Int? { await delivery.drain().map { Int($0.spooled) } }

  func erase() throws {
    try earlierSpool?.delete()
    try delivery.disable(applyingTo: nil)
  }

  private func adoptEarlierSpool() throws {
    try earlierSpool?.move(
      into: delivery.directory.appendingPathComponent("spool", isDirectory: true))
  }
}
