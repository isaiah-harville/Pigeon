import Foundation
import PigeonClientSDK

/// The recovery key passes through on its way to the screen and back. It is
/// never kept, logged, or synced.
extension CloudHistory {
  enum RecoveryKeyError: Error, Equatable {
    /// What is wrong with the typed key, in words for the user.
    case notThatKey(String)
    case noBackup
    case signedOut
    case failed
  }

  /// An earlier key stays in use until the new one is typed back.
  func makeRecoveryKey() throws -> String {
    guard mode == .on, let client = connected() else { throw RecoveryKeyError.failed }
    return try client.createRecoveryKey()
  }

  func confirmRecoveryKey(typed: String) throws {
    guard mode == .on, let client = connected() else { throw RecoveryKeyError.failed }
    do {
      try client.confirmRecoveryKey(typed: typed)
    } catch {
      throw Self.explained(error, refusal: nil)
    }
    followRecovery()
    Task { await sync() }
  }

  func turnOffRecoveryKey() throws {
    guard mode == .on, let client = connected() else { throw RecoveryKeyError.failed }
    try client.turnOffRecovery()
    followRecovery()
    Task { await sync() }
  }

  func followRecovery() {
    recovery = mode == .on ? try? client?.recoveryStatus() : nil
  }

  static func explained(
    _ error: any Error, refusal: HistoryStoreError?
  ) -> RecoveryKeyError {
    switch error {
    case MessagingError.Invalid(let message), MessagingError.WrongRecoveryKey(let message):
      .notThatKey(message.prefix(1).uppercased() + message.dropFirst() + ".")
    case MessagingError.Unknown: .noBackup
    case MessagingError.Refused where refusal == .Erased: .noBackup
    case MessagingError.Refused where refusal == .SignedOut: .signedOut
    default: .failed
    }
  }
}
