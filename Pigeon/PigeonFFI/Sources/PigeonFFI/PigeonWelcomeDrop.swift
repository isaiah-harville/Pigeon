import Foundation

/// The largest group `pigeon-core` builds (`MAX_GROUP_MEMBERS`).
public let pigeonMaximumGroupMembers = 128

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
  func decodeWelcomeDeposit() throws -> PigeonCoreRelayAction {
    let value = try Pigeon_Wire_V1_GroupWelcomeDrop(serializedBytes: payload)
    guard value.version == 1, value.locator.count == 32, !value.welcome.isEmpty,
      (1...pigeonMaximumGroupMembers).contains(Int(value.readers))
    else {
      throw PigeonCoreWireError.malformedRelayAction
    }
    return .welcomeDeposit(
      PigeonGroupWelcomeDeposit(
        coordinationID: destination, locator: value.locator, welcome: value.welcome,
        readers: value.readers))
  }

  /// The Welcome drop a `groupWelcomeFetch` item asks the host to fetch.
  public func welcomeFetch() throws -> PigeonGroupWelcomeFetch {
    guard kind == .groupWelcomeFetch, destination.count == 32, let url = URL(string: relayURL)
    else {
      throw PigeonCoreWireError.malformedRelayAction
    }
    return PigeonGroupWelcomeFetch(locator: destination, relayURL: url)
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
