//  Runs on every relay wake-up push (`mutable-content`). The SDK drains the
//  still-encrypted mailbox into the shared spool so the relay can release its
//  copy while the phone is locked, then shows the relay's fixed, content-free
//  alert unchanged. Decryption happens only in the app, after unlock.

import PigeonClientSDK

final class NotificationService: PigeonNotificationService {
  override var delivery: BackgroundDelivery? { SharedDelivery.standard }
}
