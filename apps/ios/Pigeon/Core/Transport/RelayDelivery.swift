import PigeonFFI

/// One relay connection, as `RelayDelivery` sees it.
enum RelayLink: Equatable {
  case closed
  /// `quietAndLive` when it negotiated mailbox protocol 6 or group relay
  /// protocol 10.
  case open(quietAndLive: Bool)
}

/// What a relay transport does with one outbound item on one relay, as
/// `pigeon_client::route::relay_delivery` decides it for every client.
enum RelayDelivery: Equatable {
  /// Keep it until a connection opens.
  case wait
  /// An ordinary entry: stored, and the relay may push.
  case store
  /// Stored without a push.
  case storeQuietly
  /// Sent once to the recipient's open connections and never stored: a
  /// mailbox `live` publish or a group `signal`.
  case live
  /// Done with, unsent: a live item that no open connection can carry is
  /// never held for a later one, so it cannot arrive stale.
  case retire

  /// A delivery this app does not know is an ordinary entry.
  init(_ delivery: PigeonCoreOutboundDelivery, over link: RelayLink) {
    guard case .open(let quietAndLive) = link else {
      self = delivery == .live ? .retire : .wait
      return
    }
    switch delivery {
    case .quiet: self = quietAndLive ? .storeQuietly : .store
    case .live: self = quietAndLive ? .live : .retire
    case .unspecified, .unknown: self = .store
    }
  }
}
