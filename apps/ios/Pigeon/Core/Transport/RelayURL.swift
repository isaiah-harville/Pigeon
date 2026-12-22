import Foundation

/// The one rule for a relay URL the app stores, shares, or moves to another
/// phone. It matches pigeon-core's, which refuses credentials and URLs over
/// 2,048 bytes.
nonisolated enum RelayURL {
  static let maximumBytes = 2_048
  /// The most relays in any list: the user's own, a contact's recommendation,
  /// and each list a move carries.
  static let maximumCount = 64

  static func isValid(_ url: URL) -> Bool {
    guard url.absoluteString.utf8.count <= maximumBytes,
      let scheme = url.scheme?.lowercased(), scheme == "ws" || scheme == "wss",
      url.host?.isEmpty == false, url.user == nil, url.password == nil
    else { return false }
    return true
  }

  /// Group relays come from other people's groups and invites, so they must use
  /// TLS. pigeon-core accepts the same ones.
  static func isGroupRelay(_ url: URL) -> Bool {
    guard let scheme = url.scheme?.lowercased(), scheme == "https" || scheme == "wss" else {
      return false
    }
    return url.host?.isEmpty == false && url.user == nil && url.password == nil
      && url.fragment == nil
  }

  static func parse(_ string: String) -> URL? {
    URL(string: string.trimmingCharacters(in: .whitespaces)).flatMap { isValid($0) ? $0 : nil }
  }

  /// `url` as a move carries it. Earlier builds let the user add a relay with
  /// credentials, which a contact card refuses, so the relay moves without them.
  static func movable(_ url: URL) -> URL? {
    var components = URLComponents(url: url, resolvingAgainstBaseURL: false)
    components?.user = nil
    components?.password = nil
    return components?.url.flatMap { isValid($0) ? $0 : nil }
  }
}
