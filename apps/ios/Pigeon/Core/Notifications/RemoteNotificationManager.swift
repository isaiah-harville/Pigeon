#if os(iOS)
  import UIKit
  import UserNotifications

  @MainActor
  final class RemoteNotificationManager {
    static let shared = RemoteNotificationManager()

    private(set) var deviceToken: String?

    /// Reports a token APNs issued, or nil once pushes are turned off. Before
    /// either is known it stays silent: nil would unregister the token the
    /// relays already hold.
    var onToken: ((String?) -> Void)? {
      didSet { if let deviceToken { onToken?(deviceToken) } }
    }

    /// Whether anyone took the push in.
    var onSilentPush: (([AnyHashable: Any]) async -> Bool)?

    func enable() {
      let center = UNUserNotificationCenter.current()
      center.requestAuthorization(options: [.alert, .sound, .badge]) { granted, error in
        let denied = !granted && error == nil
        Task { @MainActor in
          if granted {
            UIApplication.shared.registerForRemoteNotifications()
          } else if denied {
            self.disable()
          }
        }
      }
    }

    func disable() {
      deviceToken = nil
      onToken?(nil)
      UIApplication.shared.unregisterForRemoteNotifications()
    }

    func didRegister(tokenData: Data) {
      let hex = tokenData.hexEncoded
      deviceToken = hex
      onToken?(hex)
    }

    /// Keeps any prior token and never logs token bytes.
    func didFail(_: Error) {}
  }
#endif
