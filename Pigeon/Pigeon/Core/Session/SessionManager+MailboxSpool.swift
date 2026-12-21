import Foundation

extension SessionManager {
  private static let lateSpoolWriteDelay: Duration = .seconds(3)

  /// Applies every spooled envelope through the live inbound path and deletes
  /// each one only once it is durably consumed. Anything that needs a retry
  /// (persistence trouble, an identity move in progress) stays spooled for the
  /// next drain. Runs only while unlocked: before that the vault key is out of
  /// reach and the envelopes are safer left where they are.
  @discardableResult
  func drainMailboxSpool() -> Int {
    guard isUnlocked, isPersistenceHealthy, !isIdentityMoveFrozen, let mailboxSpool,
      let entries = try? mailboxSpool.entries(), !entries.isEmpty
    else { return 0 }
    var consumed = 0
    for entry in entries {
      guard mesh.receiveSpooled(entry.data) == .consumed else { continue }
      mailboxSpool.remove(entry)
      consumed += 1
    }
    return consumed
  }

  func relayPushArrived() {
    relayPushArrived(lateWriteDelay: Self.lateSpoolWriteDelay)
  }

  /// The extension took the message off the relay, so no live connection
  /// delivers it. iOS shows the push early when the extension runs out of time,
  /// so a last envelope can land just after the first drain.
  func relayPushArrived(lateWriteDelay: Duration) {
    drainMailboxSpool()
    Task { [weak self] in
      try? await Task.sleep(for: lateWriteDelay)
      self?.drainMailboxSpool()
    }
  }

  /// Lets the extension spool again, also after a move that a crash cut short.
  func resumeSpool() {
    try? mailboxSpool?.reopen()
    publishSpoolConfiguration()
    drainMailboxSpool()
  }

  func publishSpoolConfiguration() {
    guard let mailbox = myMailboxAddress else { return }
    let receives = (relay?.isEnabled ?? false) && !isIdentityMoveFrozen
    SharedMailboxConfig.publish(
      mailboxHex: mailbox.hexEncoded,
      relayURLs: receives ? RelaySettings.urls() + drainingRelayURLs : [])
  }
}
