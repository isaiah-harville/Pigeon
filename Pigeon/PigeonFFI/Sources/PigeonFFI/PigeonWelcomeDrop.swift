import Foundation

/// One Welcome to store on the group relay as a drop, for `readers` members.
public struct PigeonGroupWelcomeDeposit: Equatable, Sendable {
  public let coordinationID: Data
  public let locator: Data
  public let welcome: Data
  public let readers: UInt32

  public init(coordinationID: Data, locator: Data, welcome: Data, readers: UInt32) {
    self.coordinationID = coordinationID
    self.locator = locator
    self.welcome = welcome
    self.readers = readers
  }
}

/// A Welcome drop to fetch from a group relay before joining.
public struct PigeonGroupWelcomeFetch: Equatable, Sendable {
  public let locator: Data
  public let relayURL: URL

  public init(locator: Data, relayURL: URL) {
    self.locator = locator
    self.relayURL = relayURL
  }
}

extension PigeonCoreOutboundItem {
  /// The Welcome drop a `groupWelcomeFetch` item asks the host to fetch.
  public func welcomeFetch() throws -> PigeonGroupWelcomeFetch {
    guard case .welcomeFetch(let relayURL, let locator) = try route(),
      let url = URL(string: relayURL)
    else {
      throw PigeonCoreWireError.malformedRelayAction
    }
    return PigeonGroupWelcomeFetch(locator: locator, relayURL: url)
  }
}

extension PigeonApplyInbound {
  /// The bytes of a fetched Welcome drop. The core joins only if a pending
  /// fetch names their hash.
  public static func welcomeDrop(_ welcome: Data, requestID: String) throws -> Self {
    guard !welcome.isEmpty else { throw PigeonCoreWireError.malformedRelayAction }
    return Self(kind: .groupWelcome, payload: welcome, requestID: requestID)
  }
}
