//  Registers for APNs and hands the device token to the relay so it can wake a
//  suspended or terminated app. The push is content-free: the app fetches and
//  decrypts messages itself, so no message content reaches Apple.

#if os(iOS)
  import UIKit
  import UserNotifications

  @MainActor
  final class RemoteNotificationManager {
    static let shared = RemoteNotificationManager()

    private(set) var deviceToken: String?

    var onToken: ((String?) -> Void)? {
      didSet { onToken?(deviceToken) }
    }

    private init() {}

    func enable() {
      let center = UNUserNotificationCenter.current()
      center.requestAuthorization(options: [.alert, .sound, .badge]) { granted, _ in
        guard granted else { return }
        Task { @MainActor in UIApplication.shared.registerForRemoteNotifications() }
      }
    }

    func disable() {
      deviceToken = nil
      onToken?(nil)
      UIApplication.shared.unregisterForRemoteNotifications()
    }

    func didRegister(tokenData: Data) {
      let hex = tokenData.map { String(format: "%02x", $0) }.joined()
      deviceToken = hex
      onToken?(hex)
    }

    /// Keeps any prior token and never logs token bytes.
    func didFail(_: Error) {}
  }
#endif
