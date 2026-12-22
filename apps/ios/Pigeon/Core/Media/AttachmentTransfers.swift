import Foundation

/// Uploads and downloads in flight, with their progress for the chat views.
/// Nothing here is persisted: a transfer cut off by a relaunch shows as
/// failed with Retry.
@MainActor
@Observable
final class AttachmentTransfers {
  private(set) var progress: [String: Double] = [:]
  @ObservationIgnored private var tasks: [String: Task<Void, Never>] = [:]
  @ObservationIgnored let session = URLSession(configuration: .ephemeral)

  func isActive(_ key: String) -> Bool { tasks[key] != nil }

  /// Runs `operation` unless a transfer under `key` is already running.
  func start(_ key: String, _ operation: @escaping @MainActor () async -> Void) {
    guard tasks[key] == nil else { return }
    tasks[key] = Task { [weak self] in
      await operation()
      self?.tasks[key] = nil
    }
  }

  nonisolated func reporter(for id: String) -> @Sendable (Double) -> Void {
    { [weak self] value in
      Task { @MainActor [weak self] in self?.progress[id] = value }
    }
  }

  func clearProgress(_ ids: [String]) {
    for id in ids { progress[id] = nil }
  }

  /// Closes the sockets too, because a pending receive ignores cancellation.
  /// Each transfer then ends as failed, with Retry.
  func cancelAll() {
    for task in tasks.values { task.cancel() }
    session.getAllTasks { sockets in
      for socket in sockets { socket.cancel() }
    }
  }
}
