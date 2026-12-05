import Foundation
import PigeonFFI

enum GroupRelayMessageOutcome: Equatable {
  case accepted
  case rejected
  case retry
}

struct GroupRelayAuthorizationState {
  private var requiresConfirmation: Bool
  private var isConfirmed = false

  init(requiresConfirmation: Bool) {
    self.requiresConfirmation = requiresConfirmation
  }

  mutating func requireConfirmation() {
    requiresConfirmation = true
  }

  var needsConfirmation: Bool { requiresConfirmation && !isConfirmed }

  mutating func markConfirmed() {
    isConfirmed = true
  }
}

struct GroupRelayEffect: Equatable {
  let id: String
  let action: PigeonCoreRelayAction
}

/// What the relay lets an authenticated session do.
enum GroupRelayAccess: Equatable {
  /// The group's current capability.
  case full
  /// A capability the relay replaced: coordinator fetches only, until the
  /// core applies the commit that names this device's new capability and
  /// `reconfigure` reopens the connection with it.
  case catchUp

  init?(authentication response: GroupRelayProtocol.ServerFrame) {
    switch response {
    case .ok: self = .full
    case .replaced: self = .catchUp
    default: return nil
    }
  }
}

enum GroupRelayOperation: Equatable {
  case effect(GroupRelayEffect)
  case fetchMessages
  case advance(UInt64)
  case fetchCoordinator(UInt64)
}

final class GroupRelayConnection {
  var group: PigeonGroupState
  var socket: URLSessionWebSocketTask?
  var supervisor: Task<Void, Never>?
  var queue: [GroupRelayOperation] = []
  var awaiting: GroupRelayOperation?
  var ready = false
  var access = GroupRelayAccess.full
  var fetchedAfterConnect = false
  var needsMessageFetch = false
  var needsCoordinatorFetch = false
  var authorization: GroupRelayAuthorizationState

  convenience init(group: PigeonGroupState) {
    self.init(group: group, confirmsAuthorization: true)
  }

  init(group: PigeonGroupState, confirmsAuthorization: Bool) {
    self.group = group
    authorization = GroupRelayAuthorizationState(requiresConfirmation: confirmsAuthorization)
  }

  func usesSameEndpoint(as candidate: PigeonGroupState) -> Bool {
    group.groupID == candidate.groupID && group.relayURL == candidate.relayURL
      && group.capabilityPublicKey == candidate.capabilityPublicKey
      && group.capabilityID == candidate.capabilityID
  }

  func noteWake() {
    needsMessageFetch = true
    needsCoordinatorFetch = true
  }

  func scheduleNextMessagePage(after sequence: UInt64) {
    queue.insert(contentsOf: [.advance(sequence), .fetchMessages], at: 0)
  }

  func scheduleFetchesIfNeeded() {
    guard queue.isEmpty else { return }
    if !fetchedAfterConnect {
      fetchedAfterConnect = true
      queue.append(.fetchMessages)
      queue.append(.fetchCoordinator(group.coordinatorSequence))
      return
    }
    if needsMessageFetch {
      needsMessageFetch = false
      queue.append(.fetchMessages)
    }
    if needsCoordinatorFetch {
      needsCoordinatorFetch = false
      queue.append(.fetchCoordinator(group.coordinatorSequence))
    }
  }

  /// The next request to send, if any. A catch-up session sends coordinator
  /// fetches only; queued effects wait for the current capability's session.
  func takeNext() -> GroupRelayOperation? {
    guard access == .catchUp else {
      scheduleFetchesIfNeeded()
      return queue.isEmpty ? nil : queue.removeFirst()
    }
    if !fetchedAfterConnect {
      fetchedAfterConnect = true
      return .fetchCoordinator(group.coordinatorSequence)
    }
    guard
      let index = queue.firstIndex(where: { operation in
        if case .fetchCoordinator = operation { return true }
        return false
      })
    else { return nil }
    return queue.remove(at: index)
  }

  func takeRegistration() -> GroupRelayEffect? {
    guard
      let index = queue.firstIndex(where: { operation in
        if case .effect(let effect) = operation, case .registration = effect.action {
          return true
        }
        return false
      }), case .effect(let effect) = queue.remove(at: index)
    else { return nil }
    return effect
  }

  func confirmAuthorizationIfRequired(_ confirmation: () -> Bool) -> Bool {
    guard authorization.needsConfirmation else { return true }
    guard confirmation() else { return false }
    authorization.markConfirmed()
    return true
  }

  func containsEffect(id: String) -> Bool {
    if case .effect(let effect)? = awaiting, effect.id == id { return true }
    return queue.contains { operation in
      if case .effect(let effect) = operation { return effect.id == id }
      return false
    }
  }
}
