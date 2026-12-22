import Foundation
import PigeonClientSDK

/// What the unlock screen says when the chats did not open.
nonisolated enum UnlockFailure {
  static func message(for error: any Error, storageIsFull: Bool) -> String {
    switch error {
    case VaultError.missingStoredKey:
      "The storage key is missing. Pigeon preserved your identity and did not create an "
        + "empty message history."
    case EngineVaultError.stateMissing:
      "The files that hold your chats are missing. Pigeon kept your identity and changed nothing."
    case is VaultError:
      "Couldn't unlock. Please try again."
    case _ where storageIsFull:
      "Your phone is out of storage, so Pigeon couldn't open your chats. Nothing was deleted. "
        + "Free up some space and try again."
    case is SessionPersistenceError:
      "Stored data couldn't be opened. Pigeon did not reset it; restart and try again."
    default:
      "Pigeon couldn't open your chats. Nothing was deleted. Try again, and restart your "
        + "phone if this keeps happening."
    }
  }

  /// Whether a file about as large as Pigeon's own no longer fits.
  static func storageIsFull(near directory: URL) -> Bool {
    let probe = directory.appendingPathComponent("space-\(UUID().uuidString)")
    defer { try? FileManager.default.removeItem(at: probe) }
    do {
      try Data(count: 8 * 1024 * 1024).write(to: probe)
      return false
    } catch {
      return (error as? CocoaError)?.code == .fileWriteOutOfSpace
    }
  }
}
