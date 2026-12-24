import Foundation
import PigeonClientSDK
import PigeonFFI

enum ContactCardError: Error {
  case notBase64
  case undecodable(any Error)
  /// A card from before post-quantum Pigeon. The owner must share a new one.
  case legacy
}

/// The QR or link payload two people exchange to start a chat: a version 4
/// card naming its owner by member id. It is unsigned; the core checks the
/// member id when the owner's root key first arrives in the chat.
struct ContactCard: Equatable {
  let card: PigeonContactCard
  let relayURLs: [URL]

  var name: String { card.name }
  var memberID: Data { card.memberID }
  var mailboxAddress: Data { card.mailboxAddress }

  private static let shareScheme = "https"
  private static let shareHost = "pigeonwire.app"
  private static let sharePath = "/contact"
  private static let legacyShareScheme = "pigeon"
  private static let legacyShareHost = "contact"

  init(card: PigeonContactCard) {
    self.card = card
    self.relayURLs = card.relayURLs.compactMap(URL.init(string:)).filter(RelayURL.isValid)
  }

  init(bytes: Data) throws(ContactCardError) {
    do {
      self.init(card: try PigeonContactCard(decoding: bytes))
    } catch PigeonError.LegacyContactCard {
      throw .legacy
    } catch {
      throw .undecodable(error)
    }
  }

  /// Parses a scanned QR payload, a pasted code, or a share link.
  init(parsing string: String) throws(ContactCardError) {
    let trimmed = string.trimmingCharacters(in: .whitespacesAndNewlines)
    let encoded = Self.cardPayload(from: trimmed) ?? trimmed
    guard let raw = Data(base64URLEncoded: encoded) else { throw .notBase64 }
    try self.init(bytes: raw)
  }

  init?(scanned string: String) {
    guard let card = try? ContactCard(parsing: string) else { return nil }
    self = card
  }

  func encoded() -> String {
    card.encoded.base64EncodedString()
  }

  var shareURL: URL? {
    var components = URLComponents()
    components.scheme = Self.shareScheme
    components.host = Self.shareHost
    components.path = Self.sharePath
    components.fragment = "card=\(card.encoded.base64URLEncoded)"
    return components.url
  }

  static func mightBeShared(_ text: String) -> Bool {
    let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
    return trimmed.utf8.count >= 32
      && !trimmed.unicodeScalars.contains { CharacterSet.whitespacesAndNewlines.contains($0) }
  }

  private static func cardPayload(from string: String) -> String? {
    guard let components = URLComponents(string: string) else { return nil }
    let scheme = components.scheme?.lowercased()
    let host = components.host?.lowercased()
    let isUniversalLink =
      scheme == shareScheme && host == shareHost && components.path == sharePath
    let isLegacyLink = scheme == legacyShareScheme && host == legacyShareHost
    guard isUniversalLink || isLegacyLink else { return nil }
    if isUniversalLink, let fragment = components.fragment, fragment.hasPrefix("card=") {
      return String(fragment.dropFirst("card=".count))
    }
    return components.queryItems?.first { $0.name == "card" }?.value
  }
}
