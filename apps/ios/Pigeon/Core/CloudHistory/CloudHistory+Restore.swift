import Foundation
import PigeonClientSDK

/// Old messages on a phone that never had them.
extension CloudHistory {
  var asksForOldMessages: Bool { settings.asksForOldMessages }

  /// The question waits on disk, so it also comes after a crash.
  func askForOldMessages() { _ = save { $0.asksForOldMessages = true } }

  func stopAskingForOldMessages() { _ = save { $0.asksForOldMessages = false } }

  /// Looks for the backup that `key` opens, and changes nothing.
  func findBackup(key: String) async throws -> HistoryBackup {
    try await withCloud { try await $0.findHistoryBackup(key: key) }
  }

  /// Turns iCloud history on under the backup's keys. The messages come with
  /// the sync that follows.
  func restore(key: String) async throws {
    try await withCloud { client in
      _ = try await client.restoreHistory(key: key)
      guard save({ $0.become(.on, mayHoldCopy: true) }) else { throw RecoveryKeyError.failed }
      problem = nil
    }
    Task { await sync() }
  }

  /// While iCloud history is off, the store is open for this one request.
  private func withCloud<Answer>(
    _ request: (MessagingClient) async throws -> Answer
  ) async throws -> Answer {
    guard mode != .deleting, let client = connected() else { throw RecoveryKeyError.failed }
    let gate = gate
    gate?.forgetRefusal()
    defer { if mode == .off { leaveCloud() } }
    do {
      return try await request(client)
    } catch {
      throw Self.explained(error, refusal: gate?.refusal)
    }
  }
}
