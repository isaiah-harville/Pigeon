//  The APNs token our own relays were last given, and the tokens the app stopped
//  using that some own relay has not yet confirmed removing. It survives
//  relaunch, so an opt-out or a token rotation made while a relay is
//  unreachable still reaches that relay when it next authenticates. A device
//  token is not a secret, so it lives in UserDefaults; it is never logged.

import Foundation

struct PushRegistrations: Codable, Equatable {
  private(set) var current: String?
  private(set) var pendingRemovals: [String: Set<URL>] = [:]

  /// The token that stops being current stays pending at every relay in
  /// `relays` until each one confirms it. A token that becomes current again is
  /// no longer pending anywhere.
  mutating func replace(current token: String?, relays: [URL]) {
    guard token != current else { return }
    if let old = current, !relays.isEmpty {
      pendingRemovals[old, default: []].formUnion(relays)
    }
    if let token { pendingRemovals[token] = nil }
    current = token
  }

  func removals(pendingAt relay: URL) -> [String] {
    pendingRemovals.filter { $0.value.contains(relay) }.map(\.key).sorted()
  }

  mutating func confirmRemoval(of token: String, at relay: URL) {
    guard var relays = pendingRemovals[token] else { return }
    relays.remove(relay)
    pendingRemovals[token] = relays.isEmpty ? nil : relays
  }
}

struct PushRegistrationStore {
  static let standard = PushRegistrationStore(defaults: .standard)
  private static let key = "pigeon.relay.pushRegistrations"

  let defaults: UserDefaults

  func load() -> PushRegistrations {
    guard let data = defaults.data(forKey: Self.key),
      let registrations = try? JSONDecoder().decode(PushRegistrations.self, from: data)
    else { return PushRegistrations() }
    return registrations
  }

  func save(_ registrations: PushRegistrations) {
    guard let data = try? JSONEncoder().encode(registrations) else { return }
    defaults.set(data, forKey: Self.key)
  }

  /// The engine tracks tokens once it has these.
  func clear() { defaults.removeObject(forKey: Self.key) }
}
