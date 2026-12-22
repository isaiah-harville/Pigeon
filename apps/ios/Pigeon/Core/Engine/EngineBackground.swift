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
  /// The spool that the extension of versions before 2.6 filled.
  let earlierSpool: MailboxSpool?

  static var shared: EngineBackground? {
    SharedDelivery.standard.map { delivery in
      EngineBackground(delivery: delivery, earlierSpool: MailboxSpool.shared)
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
    try earlierSpool?.removeAll()
    try delivery.disable(applyingTo: nil)
  }

  /// Both spools store an envelope the same way, so each file moves as it is.
  /// One that is in both places after a crash is the same file.
  private func adoptEarlierSpool() throws {
    guard let earlierSpool else { return }
    let entries = try earlierSpool.entries()
    guard !entries.isEmpty else { return }
    let spool = delivery.directory.appendingPathComponent("spool", isDirectory: true)
    try FileManager.default.createDirectory(
      at: spool, withIntermediateDirectories: true,
      attributes: [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication])
    for entry in entries {
      let target = spool.appendingPathComponent(entry.url.lastPathComponent)
      if FileManager.default.fileExists(atPath: target.path) {
        earlierSpool.remove(entry)
      } else {
        try FileManager.default.moveItem(at: entry.url, to: target)
      }
    }
  }
}
