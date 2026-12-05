//  One pending share handed from the share extension to the app. The extension
//  writes the web URL and text another app shared; the app takes it once it is
//  unlocked and asks which chat to put it in. Nothing here is a message yet:
//  the extension never touches the vault, the Keychain, or core state, and
//  never sends. The file is `complete`-protected because both sides only run
//  while the device is unlocked.

import Foundation

nonisolated struct SharedLink: Equatable, Sendable {
  static let maximumURLBytes = 2_048
  static let maximumTextBytes = 2_048

  let url: URL?
  let text: String?

  /// Keeps only an `http` or `https` URL that fits the bound, and text cut on
  /// a character boundary to fit its bound. Nil when nothing usable is left.
  init?(url: URL?, text: String?) {
    let url = url.flatMap(Self.webURL)
    let text = text.map { Self.truncated($0.trimmingCharacters(in: .whitespacesAndNewlines)) }
      .flatMap { $0.isEmpty ? nil : $0 }
    guard url != nil || text != nil else { return nil }
    self.url = url
    self.text = text
  }

  /// The composer draft: the text, then the URL on its own line unless the
  /// text already contains it.
  var draftText: String {
    let link = url?.absoluteString
    switch (text, link) {
    case (let text?, let link?): return text.contains(link) ? text : text + "\n" + link
    case (let text?, nil): return text
    case (nil, let link?): return link
    case (nil, nil): return ""
    }
  }

  private static func webURL(_ url: URL) -> URL? {
    guard ["http", "https"].contains(url.scheme?.lowercased() ?? ""), url.host != nil,
      url.absoluteString.utf8.count <= maximumURLBytes
    else { return nil }
    return url
  }

  private static func truncated(_ text: String) -> String {
    guard text.utf8.count > maximumTextBytes else { return text }
    var result = ""
    for character in text {
      guard result.utf8.count + character.utf8.count <= maximumTextBytes else { break }
      result.append(character)
    }
    return result
  }
}

nonisolated struct SharedLinkInbox: Sendable {
  enum InboxError: Error, Equatable {
    case unavailable
  }

  /// Larger than any share `put` writes, so a bigger file was not ours.
  static let maximumFileBytes = 8 * 1_024

  let fileURL: URL

  /// The inbox in the app-group container, or `nil` when the entitlement is
  /// unavailable (for example, an unsigned build).
  static var shared: SharedLinkInbox? {
    guard
      let container = FileManager.default.containerURL(
        forSecurityApplicationGroupIdentifier: SharedMailboxConfig.appGroup)
    else { return nil }
    return SharedLinkInbox(fileURL: container.appendingPathComponent("SharedLink.json"))
  }

  /// Replaces any earlier pending share.
  func put(_ link: SharedLink) throws {
    let stored = Stored(url: link.url?.absoluteString, text: link.text)
    try JSONEncoder().encode(stored).write(
      to: fileURL, options: [.atomic, .completeFileProtection])
  }

  /// The pending share, removed so it is offered once. Nil when there is none
  /// or the file is unreadable, oversized, or malformed; a bad file is removed.
  func take() -> SharedLink? {
    guard FileManager.default.fileExists(atPath: fileURL.path),
      let data = try? Data(contentsOf: fileURL)
    else { return nil }
    try? FileManager.default.removeItem(at: fileURL)
    guard data.count <= Self.maximumFileBytes,
      let stored = try? JSONDecoder().decode(Stored.self, from: data)
    else { return nil }
    return SharedLink(url: stored.url.flatMap(URL.init(string:)), text: stored.text)
  }

  private struct Stored: Codable {
    let url: String?
    let text: String?
  }
}
