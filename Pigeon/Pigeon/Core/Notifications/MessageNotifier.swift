import Foundation
import UserNotifications

@MainActor
final class MessageNotifier: NSObject {
  private let center = UNUserNotificationCenter.current()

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
}

extension MessageNotifier: UNUserNotificationCenterDelegate {
  nonisolated func userNotificationCenter(
    _: UNUserNotificationCenter,
    willPresent _: UNNotification,
    withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void
  ) {
    completionHandler([.banner, .sound, .list])
  }
}
