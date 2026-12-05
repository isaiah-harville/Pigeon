//  A relay URL is a connection endpoint, not a secret, so it lives in
//  UserDefaults rather than the encrypted store.

import Foundation

struct RelayEntry: Equatable, Hashable {
  var url: URL
  var enabled: Bool
}

enum RelaySettings {
  static let maximumSharedRelayCount = 8
  private static let maximumSharedRelayURLLength = 2_048
  private static let key = "pigeon.relay.urls"
  private static let disabledKey = "pigeon.relay.disabled"
  private static let pushKey = "pigeon.relay.push"
  private static let droppedKey = "pigeon.relay.dropped"

  /// APNs push wake-ups are on unless the user opts out. When on, the app binds
  /// its device token to its mailbox on the official relay so a suspended app is
  /// woken to drain it. See docs/SECURITY_MODEL.md §6.1 for the privacy tradeoff.
  static var pushEnabled: Bool {
    get { isPushEnabled(in: .standard) }
    set { setPushEnabled(newValue, in: .standard) }
  }

  static func isPushEnabled(in defaults: UserDefaults) -> Bool {
    defaults.object(forKey: pushKey) as? Bool ?? true
  }

  static func setPushEnabled(_ enabled: Bool, in defaults: UserDefaults) {
    defaults.set(enabled, forKey: pushKey)
  }

  static var recommendedURL: URL {
    guard let url = URL(string: "wss://relay.pigeonwire.app/ws") else {
      preconditionFailure("Invalid built-in relay URL")
    }
    return url
  }

  static func entries() -> [RelayEntry] {
    let stored = (UserDefaults.standard.stringArray(forKey: key) ?? []).compactMap(
      URL.init(string:))
    let disabled = Set(UserDefaults.standard.stringArray(forKey: disabledKey) ?? [])
    var urls = stored
    if !urls.contains(recommendedURL) { urls.insert(recommendedURL, at: 0) }
    return urls.map { RelayEntry(url: $0, enabled: !disabled.contains($0.absoluteString)) }
  }

  static func urls() -> [URL] {
    entries().filter(\.enabled).map(\.url)
  }

  static func setEntries(_ entries: [RelayEntry]) {
    UserDefaults.standard.set(entries.map(\.url.absoluteString), forKey: key)
    let disabled = entries.filter { !$0.enabled }.map(\.url.absoluteString)
    UserDefaults.standard.set(disabled, forKey: disabledKey)
  }

  /// Holds relay URLs, times, and the random ids of card updates, none of them
  /// secret. It sits beside the relay list so a relaunch while locked still
  /// reads the dropped relays.
  static var droppedRelays: DroppedRelays {
    get {
      guard let data = UserDefaults.standard.data(forKey: droppedKey) else {
        return DroppedRelays()
      }
      return (try? JSONDecoder().decode(DroppedRelays.self, from: data)) ?? DroppedRelays()
    }
    set {
      UserDefaults.standard.set(try? JSONEncoder().encode(newValue), forKey: droppedKey)
    }
  }

  static func isValidEndpoint(_ string: String) -> Bool {
    guard let url = URL(string: string.trimmingCharacters(in: .whitespaces)),
      let scheme = url.scheme?.lowercased(), scheme == "ws" || scheme == "wss",
      url.host?.isEmpty == false
    else { return false }
    return true
  }

  static func sanitizeSharedRelayURLs(_ strings: [String]) -> [String] {
    guard strings.count <= maximumSharedRelayCount else { return [] }
    var seen = Set<String>()
    var accepted: [String] = []
    for string in strings {
      guard string.utf8.count <= maximumSharedRelayURLLength,
        let url = URL(string: string), isValidEndpoint(string),
        url.user == nil, url.password == nil
      else { return [] }
      let canonical = url.absoluteString
      if seen.insert(canonical).inserted { accepted.append(canonical) }
    }
    return accepted
  }

  /// Plain `ws://` exposes relay metadata (mailbox keys, timing, sizes) to the
  /// network and lets a path attacker drop or reorder deposits. Message content
  /// stays end-to-end encrypted either way.
  static func isSecureEndpoint(_ url: URL) -> Bool {
    url.scheme?.lowercased() == "wss"
  }
}
