import PigeonClientSDK

final class NotificationService: PigeonNotificationService {
  override var delivery: BackgroundDelivery? { SharedDelivery.standard }
}
