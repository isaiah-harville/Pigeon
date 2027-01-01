import PigeonClientSDK
import UIKit

/// Time from iOS to go on sending after the user leaves the app.
@MainActor
final class SendingTime {
  /// Starts the time and returns what ends it. iOS calls the argument when the
  /// time runs out.
  typealias Begin = (@escaping @MainActor () -> Void) -> @MainActor () -> Void

  private let begin: Begin
  private var end: (@MainActor () -> Void)?
  /// iOS gives no more until the user has opened the app again.
  private var isUsedUp = false

  init(begin: @escaping Begin) { self.begin = begin }

  func take() {
    guard end == nil, !isUsedUp else { return }
    end = begin { [weak self] in
      self?.isUsedUp = true
      self?.giveBack()
    }
  }

  func renew() {
    giveBack()
    isUsedUp = false
  }

  func giveBack() {
    end?()
    end = nil
  }

  static func fromSystem(whenOver: @escaping @MainActor () -> Void) -> @MainActor () -> Void {
    let task = UIApplication.shared.beginBackgroundTask(withName: "Send to own devices") {
      MainActor.assumeIsolated { whenOver() }
    }
    return { UIApplication.shared.endBackgroundTask(task) }
  }
}

extension SessionManager {
  /// Copies for the user's other devices leave late, and the app would stop
  /// before they do.
  func keepSending() {
    guard !isAppActive else {
      sendingTime.renew()
      return
    }
    let isNeeded =
      isUnlocked && !isIdentityMoveFrozen && mayConnect
      && (try? engine?.hasCopiesToSend()) == true
    if isNeeded { sendingTime.take() } else { sendingTime.giveBack() }
  }
}
