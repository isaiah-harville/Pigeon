import CryptoKit
import Foundation
import PigeonFFI

extension SessionManager {
  enum GroupRecoveryError: Error, Equatable {
    case inactiveGroup
    case unauthorized
    case invalidRelay
    case invalidCoordinatorKey
    case coordinatorMismatch
  }

  @discardableResult
  func recoverGroup(
    _ group: ChatGroup,
    using replacementRelayURL: URL
  ) async throws -> PigeonCoreOutput {
    guard group.isActive(for: myID) else {
      throw GroupRecoveryError.inactiveGroup
    }
    guard group.admins.contains(myID) else {
      throw GroupRecoveryError.unauthorized
    }
    guard GroupRelayTransport.endpoint(for: replacementRelayURL) != nil
    else { throw GroupRecoveryError.invalidRelay }

    let coordinatorKey = try await resolveGroupCoordinatorKey(replacementRelayURL)
    guard GroupRelayCoordinatorKey.isValid(coordinatorKey) else {
      throw GroupRecoveryError.invalidCoordinatorKey
    }

    var coordinationID: Data
    repeat {
      coordinationID = SymmetricKey(size: .bits256).withUnsafeBytes { Data($0) }
    } while coordinationID == coreGroup(group.groupID)?.coordinationID

    return try executeCore(
      PigeonCoreCommand(
        id: "recover-group:\(UUID().uuidString.lowercased())",
        body: .beginGroupRecovery(
          PigeonBeginGroupRecovery(
            groupID: group.groupID,
            replacementRelayURL: replacementRelayURL.absoluteString,
            replacementCoordinationID: coordinationID,
            replacementCoordinatorPublicKey: coordinatorKey))))
  }

  private func coreGroup(_ groupID: Data) -> PigeonGroupState? {
    coreGroups.first { $0.groupID == groupID }
  }

  @discardableResult
  func changeGroupRelay(
    _ group: ChatGroup,
    to relayURL: URL
  ) async throws -> PigeonCoreOutput {
    guard !group.dissolved, group.owner == myID else {
      throw GroupRecoveryError.unauthorized
    }
    guard GroupRelayTransport.endpoint(for: relayURL) != nil
    else { throw GroupRecoveryError.invalidRelay }
    let coordinatorKey = try await resolveGroupCoordinatorKey(relayURL)
    guard coordinatorKey == coreGroup(group.groupID)?.coordinatorPublicKey else {
      throw GroupRecoveryError.coordinatorMismatch
    }
    return try changeGroupPolicy(
      .relayChanged, in: group, subject: nil,
      stringValue: relayURL.absoluteString)
  }
}
