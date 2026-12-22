//  Runs on every relay wake-up push (`mutable-content`). It drains the
//  still-encrypted mailbox into the device spool so the relay can release its
//  copy while the phone is locked, then shows the relay's fixed, content-free
//  alert unchanged. Decryption happens only in the app, after unlock.

import Foundation
import UserNotifications

final class NotificationService: UNNotificationServiceExtension {
  /// iOS allows roughly 30 seconds; leave headroom to deliver the alert.
  private static let drainBudget: Duration = .seconds(20)

  private var delivery: AlertDelivery?
  private var work: Task<Void, Never>?

  override func didReceive(
    _ request: UNNotificationRequest,
    withContentHandler contentHandler: @escaping (UNNotificationContent) -> Void
  ) {
    let delivery = AlertDelivery(content: request.content, handler: contentHandler)
    self.delivery = delivery
    let deadline = ContinuousClock.now + Self.drainBudget
    work = Task {
      await Self.drain(until: deadline)
      delivery.deliver()
    }
  }

  override func serviceExtensionTimeWillExpire() {
    work?.cancel()
    delivery?.deliver()
  }

  private static func drain(until deadline: ContinuousClock.Instant) async {
    guard let config = SharedMailboxConfig.load(),
      !config.relayURLs.isEmpty,
      let spool = MailboxSpool.shared,
      let key = SharedIdentityKey.load()
    else { return }
    _ = await MailboxDrainer(spool: spool, config: config, signingKey: key).drain(until: deadline)
  }
}

/// Hands the alert to iOS once, from the drain task or the expiry callback,
/// whichever comes first. Apple's content handler may be called from any
/// thread, and the request's content is immutable; the lock guards the handler.
private final class AlertDelivery: @unchecked Sendable {
  private let lock = NSLock()
  private let content: UNNotificationContent
  private var handler: ((UNNotificationContent) -> Void)?

  init(content: UNNotificationContent, handler: @escaping (UNNotificationContent) -> Void) {
    self.content = content
    self.handler = handler
  }

  func deliver() {
    let handler = lock.withLock {
      defer { self.handler = nil }
      return self.handler
    }
    handler?(content)
  }
}
