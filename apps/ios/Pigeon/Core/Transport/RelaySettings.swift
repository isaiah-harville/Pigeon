//  A relay URL is a connection endpoint, not a secret, so it lives in
//  UserDefaults rather than the encrypted store.

import Foundation

struct RelayEntry: Equatable, Hashable {
  var url: URL
  var enabled: Bool
}

enum RelaySettings {
  private static let key = "pigeon.relay.urls"
  private static let disabledKey = "pigeon.relay.disabled"
  private static let pushKey = "pigeon.relay.push"
  private static let droppedKey = "pigeon.relay.dropped"
  private static let incompatibleKey = "pigeon.relay.incompatible"
  private static let signInRemovedKey = "pigeon.relay.signInRemoved"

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

  /// Relays an earlier version saved with a username and password, kept here
  /// without them, that have not connected since.
  static var signInRemoved: Set<URL> {
    get { storedURLs(signInRemovedKey) }
    set { store(newValue, forKey: signInRemovedKey) }
  }

  /// Relays that answered with a protocol this version cannot speak, and have
  /// not answered better since.
  static var incompatible: Set<URL> {
    get { storedURLs(incompatibleKey) }
    set { store(newValue, forKey: incompatibleKey) }
  }

  private static func storedURLs(_ key: String) -> Set<URL> {
    Set((UserDefaults.standard.stringArray(forKey: key) ?? []).compactMap(URL.init(string:)))
  }

  private static func store(_ urls: Set<URL>, forKey key: String) {
    UserDefaults.standard.set(urls.map(\.absoluteString).sorted(), forKey: key)
  }

  /// Earlier versions let the user add a relay with credentials in its URL,
  /// which the engine refuses.
  static func removeSignIns() {
    let stored = entries()
    guard stored.contains(where: { $0.url.user != nil || $0.url.password != nil }) else { return }
    let plain = withoutSignIns(stored)
    signInRemoved.formUnion(plain.removed)
    setEntries(plain.entries)
  }

  /// Two entries that differed only in their credentials become one, on if
  /// either was.
  static func withoutSignIns(_ stored: [RelayEntry]) -> (
    entries: [RelayEntry], removed: Set<URL>
  ) {
    var kept: [RelayEntry] = []
    var removed: Set<URL> = []
    for entry in stored {
      guard let url = RelayURL.movable(entry.url) else { continue }
      if url != entry.url { removed.insert(url) }
      if let index = kept.firstIndex(where: { $0.url == url }) {
        kept[index].enabled = kept[index].enabled || entry.enabled
      } else {
        kept.append(RelayEntry(url: url, enabled: entry.enabled))
      }
    }
    return (kept, removed)
  }

  /// Holds relay URLs, times, and the random ids of card updates, none of them
  /// secret. Only the import reads it.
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

  static func forgetDroppedRelays() { UserDefaults.standard.removeObject(forKey: droppedKey) }

  /// The relays a contact recommends, or none if any is invalid.
  static func sanitizeSharedRelayURLs(_ strings: [String]) -> [String] {
    guard strings.count <= RelayURL.maximumCount else { return [] }
    var accepted: [String] = []
    for string in strings {
      guard let url = URL(string: string), RelayURL.isValid(url) else { return [] }
      if !accepted.contains(url.absoluteString) { accepted.append(url.absoluteString) }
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
