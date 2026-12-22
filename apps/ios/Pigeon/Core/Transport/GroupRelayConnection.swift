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
  var delivery: PigeonCoreOutboundDelivery = .unspecified

  /// A live item (typing): sent at most once, as a `signal` on a protocol 10
  /// session, or retired unsent.
  var isLive: Bool {
    guard delivery == .live, case .append = action else { return false }
    return true
  }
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
  var fetchedAfterConnect = false {
    didSet { if !fetchedAfterConnect { readBacklog = false } }
  }
  /// The last page was empty and no `wake` has come since. A signal comes after
  /// everything in the log, so applied sooner it would age out the keys of the
  /// messages it skips.
  private(set) var readBacklog = false
  var needsMessageFetch = false
  var needsCoordinatorFetch = false
  var authorization: GroupRelayAuthorizationState
  /// The relay negotiated group relay protocol 10.
  var quietAndLive = false
  /// Live items sent or retired, so a later reconcile never queues them again.
  var spentLive: Set<String> = []
  /// Live items done with, sent or not, that the core has not yet taken as
  /// delivered.
  var liveToAcknowledge: [GroupRelayEffect] = []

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
    readBacklog = false
    needsMessageFetch = true
    needsCoordinatorFetch = true
  }

  /// The log had no more entries. A `wake` during the fetch means it has now.
  func noteEmptyPage() {
    readBacklog = !needsMessageFetch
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

  /// Moves every queued live item to `liveToAcknowledge`, unsent, so none
  /// waits for a later session and arrives stale.
  func retireLive() {
    var kept: [GroupRelayOperation] = []
    for operation in queue {
      if case .effect(let effect) = operation, effect.isLive {
        finishLive(effect)
      } else {
        kept.append(operation)
      }
    }
    queue = kept
  }

  func finishLive(_ effect: GroupRelayEffect) {
    spentLive.insert(effect.id)
    liveToAcknowledge.append(effect)
  }

  /// The next request to send, if any. A catch-up session sends coordinator
  /// fetches only; queued effects wait for the current capability's session.
  /// Live items go only on a protocol 10 session with full access.
  func takeNext() -> GroupRelayOperation? {
    if !quietAndLive || access == .catchUp { retireLive() }
    guard access == .catchUp else {
      scheduleFetchesIfNeeded()
      guard !queue.isEmpty else { return nil }
      let operation = queue.removeFirst()
      if case .effect(let effect) = operation, effect.isLive { spentLive.insert(effect.id) }
      return operation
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

  /// Drops queued effects the core no longer holds.
  func keepEffects(in ids: Set<String>) {
    queue.removeAll { operation in
      if case .effect(let effect) = operation { return !ids.contains(effect.id) }
      return false
    }
    spentLive.formIntersection(ids)
  }

  /// Queues an effect this connection does not hold and has not sent or
  /// retired as a live item, and says whether it did.
  func enqueue(_ effect: GroupRelayEffect) -> Bool {
    guard !containsEffect(id: effect.id), !spentLive.contains(effect.id) else { return false }
    queue.append(.effect(effect))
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
