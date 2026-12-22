import Foundation

/// The mail that the notification extension of versions before 2.6 stored. It
/// acked each envelope to the relay first, so these are the only copies.
nonisolated struct EarlierSpool: Sendable {
  let directory: URL

  /// Nil when the app group is unavailable, as in an unsigned build.
  static var shared: Self? {
    FileManager.default
      .containerURL(forSecurityApplicationGroupIdentifier: SharedMailboxConfig.appGroup)
      .map { Self(directory: $0.appendingPathComponent("MailboxSpool", isDirectory: true)) }
  }

  /// Moves every envelope into the engine's spool, then deletes this one. Both
  /// name and store an envelope the same way, so one that is in both after a
  /// crash is the same file.
  func move(into spool: URL) throws {
    let files = FileManager.default
    guard files.fileExists(atPath: directory.path) else { return }
    let envelopes = try files.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)
      .filter { $0.pathExtension == "envelope" }
    if !envelopes.isEmpty {
      try files.createDirectory(
        at: spool, withIntermediateDirectories: true,
        attributes: [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication])
    }
    for envelope in envelopes {
      let target = spool.appendingPathComponent(envelope.lastPathComponent)
      if !files.fileExists(atPath: target.path) {
        try files.moveItem(at: envelope, to: target)
      }
    }
    try synchronize(spool)
    try delete()
  }

  /// Throws unless the deletion is on stable storage.
  func delete() throws {
    guard FileManager.default.fileExists(atPath: directory.path) else { return }
    try FileManager.default.removeItem(at: directory)
    try synchronize(directory.deletingLastPathComponent())
  }

  private func synchronize(_ directory: URL) throws {
    guard FileManager.default.fileExists(atPath: directory.path) else { return }
    let descriptor = open(directory.path, O_RDONLY)
    guard descriptor >= 0 else { throw CocoaError(.fileWriteUnknown) }
    defer { close(descriptor) }
    guard fsync(descriptor) == 0 else { throw CocoaError(.fileWriteUnknown) }
  }
}
