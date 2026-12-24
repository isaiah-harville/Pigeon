/// What to ask someone who sets up another of their devices. It is saved, so
/// the question also comes after a crash.
enum DeviceSetup: String {
  static let key = "pigeon.device-setup"

  case done
  case link
}
