// When enabled, the long-term identity keys use `afterFirstUnlock` so a locked
// background relaunch can read them, authenticate to the relay, and post a content-free
// notification; messages stay sealed until unlock. When disabled, keys use `whenUnlocked`.
// On by default: most users want notifications, and the at-rest exposure is narrow.

import Foundation

enum BackgroundDelivery {
  private static let key = "pigeon.background.delivery"

  static var isEnabled: Bool {
    get { UserDefaults.standard.object(forKey: key) as? Bool ?? true }
    set { UserDefaults.standard.set(newValue, forKey: key) }
  }

  static var accessibility: KeychainAccessibility {
    isEnabled ? .afterFirstUnlock : .whenUnlocked
  }
}
