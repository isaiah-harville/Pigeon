import Foundation
import PigeonClientSDK

/// Receiving while the app is locked or suspended, and the push that wakes it.
extension SessionManager {
  private static let lateSpoolWriteDelay: Duration = .seconds(3)

  /// The extension drains only while this phone receives at all.
  func updateBackground() {
    guard let engine, let background else { return }
    do {
      if connectivityEnabled, !isIdentityMoveFrozen {
        try background.enable(for: engine)
      } else {
        try background.disable(for: engine)
      }
    } catch {
      note(.spoolUnreadable)
    }
  }

  func drainMailboxSpool() {
    guard isUnlocked, let engine, isPersistenceHealthy, !isIdentityMoveFrozen else { return }
    do {
      try background?.receive(into: engine)
    } catch {
      note(.spoolUnreadable)
    }
    absorbEngineEvents()
  }

  func relayPushArrived() {
    relayPushArrived(lateWriteDelay: Self.lateSpoolWriteDelay)
  }

  /// The extension took the message off the relay, so no live connection
  /// delivers it. iOS shows the push early when the extension runs out of time,
  /// so a last envelope can land just after the first drain.
  func relayPushArrived(lateWriteDelay: Duration) {
    guard isUnlocked else {
      drainWhileLocked()
      return
    }
    drainMailboxSpool()
    Task { [weak self] in
      try? await Task.sleep(for: lateWriteDelay)
      self?.drainMailboxSpool()
    }
  }

  /// Before the first unlock of this run the vault key is out of reach, so mail
  /// is stored sealed as it came and the user is told once, without content.
  func drainWhileLocked() {
    guard !isUnlocked, let background, ConnectivitySettings.isEnabled else { return }
    Task { [weak self] in
      let stored = await background.drain() ?? 0
      guard stored > 0, let self else { return }
      guard !self.isUnlocked else {
        self.drainMailboxSpool()
        return
      }
      guard !self.announcedWhileLocked else { return }
      self.announcedWhileLocked = true
      self.presenter.notifyLocal()
    }
  }

  func setPushToken(_ token: String?) {
    pushToken = .some(token)
    applyPushToken()
  }

  private func applyPushToken() {
    guard let pushToken, let engine, !isIdentityMoveFrozen else { return }
    do {
      try engine.setPushToken(token: pushToken)
      updateBackground()
    } catch {
      note(.coreUnavailable)
    }
  }

  /// Hands over every token an earlier version registered, the current one last.
  /// The engine withdraws each one that another replaces.
  func adoptPushRegistrations() {
    guard let engine else { return }
    let earlier = PushRegistrationStore.standard.load()
    if earlier != PushRegistrations() {
      do {
        for token in earlier.pendingRemovals.keys.sorted() {
          try engine.setPushToken(token: token)
        }
        try engine.setPushToken(token: earlier.current)
        PushRegistrationStore.standard.clear()
      } catch {
        note(.coreUnavailable)
      }
    }
    applyPushToken()
  }
}
