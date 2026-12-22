import Foundation
import PigeonClientSDK
import PigeonFFI

/// What the import takes from the app's own lists. The SDK refuses the whole
/// state if one entry is malformed, so an entry it would refuse is repaired or
/// left out here, and never keeps someone from their chats.
nonisolated struct EngineImportSource {
  var name: String
  var relays: [URL]
  var dropped: DroppedRelays
  var contacts: [Contact]
  var blocked: [BlockedContact]
  /// Relays the user's groups used before a change, where earlier attachments
  /// still are.
  var groupFormerRelays: [String]
  var ownMemberID: Data
}

nonisolated extension AppState {
  init(_ source: EngineImportSource, now: Date) {
    let reading = source.dropped.reading(now: now)
    var listed: Set<Data> = [source.ownMemberID]
    self.init(
      name: source.name,
      relays: Self.usable(source.relays),
      droppedRelays: source.dropped.relays.filter { reading.contains($0.url) }
        .compactMap(ImportedDroppedRelay.init),
      formerRelays: source.dropped.relays
        .filter { !reading.contains($0.url) && now < $0.droppedAt + 2 * DroppedRelays.lifetime }
        .compactMap(ImportedFormerRelay.init)
        + Self.usable(source.groupFormerRelays.compactMap(URL.init(string:)))
        .map { ImportedFormerRelay(url: $0, leftAtMs: now.unixMilliseconds) },
      announceRelays: source.dropped.pendingMove != nil,
      contacts: source.contacts.filter { listed.insert($0.id).inserted }
        .compactMap(ImportedContact.init),
      blocked: source.blocked.map { blocked in
        ImportedBlock(memberId: blocked.id.hexEncoded, name: blocked.displayName)
      })
  }

  /// Earlier builds let the user save a relay with credentials in its URL,
  /// which the SDK refuses.
  static func usable(_ urls: [URL]) -> [String] {
    var kept: [String] = []
    for url in urls.compactMap(RelayURL.movable).map(\.absoluteString)
    where !kept.contains(url) {
      kept.append(url)
    }
    return kept
  }
}

nonisolated extension ImportedDroppedRelay {
  init?(_ relay: DroppedRelays.Relay) {
    guard let url = RelayURL.movable(relay.url) else { return nil }
    self.init(
      url: url.absoluteString, droppedAtMs: relay.droppedAt.unixMilliseconds,
      awaiting: relay.awaiting.sorted())
  }
}

nonisolated extension ImportedFormerRelay {
  init?(_ relay: DroppedRelays.Relay) {
    guard let url = RelayURL.movable(relay.url) else { return nil }
    let leftAt = relay.drainedAt ?? relay.droppedAt + DroppedRelays.lifetime
    self.init(url: url.absoluteString, leftAtMs: leftAt.unixMilliseconds)
  }
}

nonisolated extension ImportedContact {
  /// Nil without a card, which every contact has until the import.
  init?(_ contact: Contact) {
    guard let card = contact.card else { return nil }
    let relays = AppState.usable(contact.relayURLs)
    let preferred = contact.preferredRelayURL.flatMap(RelayURL.movable)?.absoluteString
    self.init(
      card: card.encoded, name: contact.displayName, relays: relays,
      preferredRelay: preferred.flatMap { relays.contains($0) ? $0 : nil },
      relationship: Relationship(contact.requestState),
      verifiedInPerson: contact.verifiedInPerson, cardIssuedAtMs: contact.cardIssuedAt)
  }
}

nonisolated extension Relationship {
  init(_ state: ContactRequestState) {
    self =
      switch state {
      case .none: .contact
      case .incoming: .incomingRequest
      case .outgoing: .outgoingRequest
      }
  }
}

nonisolated extension Date {
  var unixMilliseconds: Int64 { Int64(timeIntervalSince1970 * 1_000) }
}
