import Foundation

/// The APNs token a version before 2.6 last gave its relays, and the tokens
/// some relay had not yet confirmed removing. A device token is not a secret,
/// so it is in UserDefaults; it is never logged.
struct PushRegistrations: Codable, Equatable {
  static let key = "pigeon.relay.pushRegistrations"

  var current: String?
  var pendingRemovals: [String: Set<URL>] = [:]

  static func load() -> Self {
    guard let data = UserDefaults.standard.data(forKey: key),
      let registrations = try? JSONDecoder().decode(Self.self, from: data)
    else { return Self() }
    return registrations
  }

  /// The engine tracks tokens once it has these.
  static func clear() { UserDefaults.standard.removeObject(forKey: key) }
}
