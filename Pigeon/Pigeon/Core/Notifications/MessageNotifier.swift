import Foundation
import UserNotifications

@MainActor
final class MessageNotifier: NSObject {
  private let center = UNUserNotificationCenter.current()

  /// True while the app is unlocked and in front. It then decrypts each message
  /// and raises its own banner per chat, honoring mute, so the relay's generic
  /// alert would only duplicate it.
  var handlesIncomingItself: () -> Bool = { false }

  var onRelayPush: () -> Void = {}

  func start() {
    center.delegate = self
    center.requestAuthorization(options: [.alert, .sound, .badge]) { _, _ in }
  }

  /// Reveals no content or sender; it only prompts the user to open the app.
  func notifyIncomingMessage() {
    let content = UNMutableNotificationContent()
    content.title = "New message"
    content.body = "Open Pigeon to read your message."
    content.sound = .default
    let request = UNNotificationRequest(
      identifier: UUID().uuidString, content: content, trigger: nil)
    center.add(request)
  }

  func received(isRelayPush: Bool) -> UNNotificationPresentationOptions {
    if isRelayPush { onRelayPush() }
    return Self.presentation(
      isRelayPush: isRelayPush, appHandlesIncoming: handlesIncomingItself())
  }

  static func presentation(isRelayPush: Bool, appHandlesIncoming: Bool)
    -> UNNotificationPresentationOptions
  {
    isRelayPush && appHandlesIncoming ? [] : [.banner, .sound, .list]
  }
}

extension MessageNotifier: UNUserNotificationCenterDelegate {
  nonisolated func userNotificationCenter(
    _: UNUserNotificationCenter, willPresent notification: UNNotification
  ) async -> UNNotificationPresentationOptions {
    let isRelayPush = notification.request.trigger is UNPushNotificationTrigger
    return await MainActor.run { received(isRelayPush: isRelayPush) }
  }
}
