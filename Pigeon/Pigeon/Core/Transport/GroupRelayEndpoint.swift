import Foundation
import PigeonFFI

/// Group relay URLs arrive in peer-supplied group state and invites, so they
/// must use TLS. This matches `pigeon-core`, which accepts only `https://` and
/// `wss://` group relays.
enum GroupRelayEndpoint {
  static func url(for relayURL: URL?, path: String) -> URL? {
    guard let relayURL,
      var components = URLComponents(url: relayURL, resolvingAgainstBaseURL: false),
      components.host?.isEmpty == false,
      components.user == nil, components.password == nil, components.fragment == nil
    else { return nil }
    switch components.scheme?.lowercased() {
    case "https", "wss": components.scheme = "wss"
    default: return nil
    }
    components.path = path
    components.query = nil
    return components.url
  }
}

extension GroupRelayTransport {
  static func endpoint(for relayURL: URL?) -> URL? {
    GroupRelayEndpoint.url(for: relayURL, path: "/group/ws")
  }
}

extension GroupRelayProtocol.CoordinatorReceipt {
  var publicValue: PigeonCoordinatorReceipt {
    PigeonCoordinatorReceipt(
      coordinationID: coordinationID, sequence: sequence,
      priorReceiptHash: priorReceiptHash, claimedBaseEpoch: claimedBaseEpoch,
      entryHash: entryHash, signature: signature)
  }
}
