import Foundation
import PigeonFFI

extension SessionManager {
  func confirmGroupRelayAuthorization(groupID: Data, capabilityID: Data) -> Bool {
    guard isUnlocked, isPersistenceHealthy else { return false }
    do {
      try executeCore(
        PigeonCoreCommand(
          id: Self.coreCommandID(
            "confirm-group-relay", "\(groupID.hexEncoded):\(capabilityID.hexEncoded)"),
          body: .confirmGroupRelayAuthorization(
            PigeonConfirmGroupRelayAuthorization(
              groupID: groupID, capabilityID: capabilityID))))
      return true
    } catch {
      return false
    }
  }

  /// Hands the core a fetched Welcome drop. A drop the relay no longer has,
  /// or bytes the core refuses, can never join this device, so the fetch ends. A
  /// failure of this device, such as a full core, keeps it.
  func settleWelcomeFetch(_ itemID: String, welcome: Data?) -> Bool {
    guard isUnlocked, isPersistenceHealthy, !isIdentityMoveFrozen, coreClient != nil else {
      return false
    }
    guard let welcome, !welcome.isEmpty else { return acknowledgeCoreOutbound(itemID) }
    let commandID = Self.coreCommandID("welcome-drop", itemID)
    do {
      try executeCore(
        PigeonCoreCommand(
          id: commandID,
          body: .applyInbound(try .welcomeDrop(welcome, requestID: commandID))))
      return true
    } catch {
      guard TransportMessageDisposition(pairwiseFailure: error) == .consumed else { return false }
      return acknowledgeCoreOutbound(itemID)
    }
  }
}
