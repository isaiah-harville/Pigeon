import Foundation
import PigeonFFI

/// The server a relay URL names. Only `wss://`, and `https://` as group state
/// may write it, name one.
struct RelayOrigin: Hashable {
  let host: String
  let port: Int

  init?(_ relayURL: URL?) {
    guard let endpoint = GroupRelayEndpoint.url(for: relayURL, path: ""),
      let host = endpoint.host?.lowercased()
    else { return nil }
    self.host = host
    port = endpoint.port ?? 443
  }
}

extension SessionManager {
  /// A pointer's relay is the sender's claim, and connecting to it shows that
  /// server this device's IP address. Senders store a 1:1 attachment on one of
  /// the recipient's relays and a group attachment on the group's relay, so
  /// nothing legitimate is anywhere else.
  func holdsAttachments(relayURL: String, at location: AttachmentLocation) -> Bool {
    guard let named = RelayOrigin(URL(string: relayURL)) else { return false }
    let relays: [URL?]
    switch location {
    case .direct:
      relays = RelaySettings.urls() + RelaySettings.droppedRelays.holdingAttachments(now: Date())
    case .group(let groupID, _):
      let current = groups.first { $0.groupID == groupID }.map(\.relayURL)
      let former = groupConversations[groupID]?.formerRelays?.urls ?? []
      relays = ([current].compactMap(\.self) + former).map(URL.init(string:))
    }
    return relays.contains { RelayOrigin($0) == named }
  }

  /// A group's earlier attachments stay on the relay it used before a change.
  func rememberFormerRelays(changedBy newGroups: [(groupID: Data, relayURL: String)]) {
    for group in groups {
      guard let next = newGroups.first(where: { $0.groupID == group.groupID }),
        next.relayURL != group.relayURL
      else { continue }
      groupConversations[group.groupID, default: GroupConversation(id: group.groupID)]
        .rememberFormerRelay(group.relayURL)
    }
  }
}
