import Foundation
import PigeonClientSDK

extension SessionManager {
  enum GroupRecoveryError: Error, Equatable {
    case inactiveGroup
    case unauthorized
    case invalidRelay
    case relayUnreachable
    case coordinatorMismatch
  }

  /// Moves a group whose relay is gone to another one.
  func recoverGroup(_ group: ChatGroup, using replacementRelayURL: URL) async throws {
    guard group.isActive(for: myID) else { throw GroupRecoveryError.inactiveGroup }
    guard group.admins.contains(myID) else { throw GroupRecoveryError.unauthorized }
    try await moveGroup(to: replacementRelayURL) { engine, relay in
      try await engine.recoverGroup(groupId: group.groupID.hexEncoded, relayUrl: relay)
    }
  }

  /// Gives a group's relay its new address. The relay must be the same one:
  /// it signs the group's changes.
  func changeGroupRelay(_ group: ChatGroup, to relayURL: URL) async throws {
    guard !group.dissolved, group.owner == myID else { throw GroupRecoveryError.unauthorized }
    try await moveGroup(to: relayURL) { engine, relay in
      do {
        try await engine.moveGroup(groupId: group.groupID.hexEncoded, relayUrl: relay)
      } catch MessagingError.Refused {
        throw GroupRecoveryError.coordinatorMismatch
      }
    }
  }

  private func moveGroup(
    to relayURL: URL, _ move: (any MessagingClientProtocol, String) async throws -> Void
  ) async throws {
    guard GroupRelayEndpoint.url(for: relayURL, path: "/group/ws") != nil
    else { throw GroupRecoveryError.invalidRelay }
    do {
      try await move(requireEngine(), relayURL.absoluteString)
    } catch MessagingError.Relay {
      throw GroupRecoveryError.relayUnreachable
    }
    absorbEngineEvents()
  }
}
