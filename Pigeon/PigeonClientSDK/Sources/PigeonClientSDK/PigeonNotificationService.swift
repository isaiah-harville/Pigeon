// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import UserNotifications

/// The principal class of a host's notification service extension, which
/// iOS runs on each push from the host's relay. It drains the mailbox into
/// the spool, then shows the alert. Subclass it, return the app's
/// `BackgroundDelivery` from `delivery`, and replace the relay's text in
/// `alert` with the app's own. It never decrypts, so the alert can say only
/// that a message arrived.
open class PigeonNotificationService: UNNotificationServiceExtension {
  /// iOS allows about 30 seconds; this leaves time to show the alert.
  public static let drainBudget: Duration = .seconds(20)

  private var once: AlertOnce?
  private var work: Task<Void, Never>?

  /// The app's background delivery, or `nil` to show the alert only.
  open var delivery: BackgroundDelivery? { nil }

  /// The alert to show, from the relay's alert. It is the same for every
  /// message.
  open func alert(_ content: UNMutableNotificationContent) -> UNNotificationContent {
    content
  }

  override open func didReceive(
    _ request: UNNotificationRequest,
    withContentHandler contentHandler: @escaping (UNNotificationContent) -> Void
  ) {
    let content =
      (request.content.mutableCopy() as? UNMutableNotificationContent).map(alert)
      ?? request.content
    let once = AlertOnce(content: content, handler: contentHandler)
    self.once = once
    let (delivery, budget) = (self.delivery, Self.drainBudget)
    work = Task {
      if let delivery { _ = await delivery.drain(budget: budget) }
      once.deliver()
    }
  }

  override open func serviceExtensionTimeWillExpire() {
    work?.cancel()
    once?.deliver()
  }
}

/// Hands the alert to iOS once, from the drain or the expiry callback,
/// whichever comes first. iOS may call either from any thread.
private final class AlertOnce: @unchecked Sendable {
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
