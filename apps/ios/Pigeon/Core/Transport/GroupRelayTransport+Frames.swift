import CryptoKit
import Foundation
import PigeonFFI

extension GroupRelayTransport {
  func handle(
    _ frame: GroupRelayProtocol.ServerFrame,
    for connection: Connection
  ) throws {
    switch frame {
    case .wake:
      connection.noteWake()
    case .signal(let ciphertext):
      if connection.readBacklog {
        _ = onMessage?(
          ciphertext,
          Self.signalRequestID(ciphertext, coordinationID: connection.group.coordinationID))
      }
    case .entries(let entries):
      guard connection.awaiting == .fetchMessages else { throw RelayError.protocolError }
      connection.awaiting = nil
      try consume(entries, for: connection)
    case .appended:
      try completeSimpleEffect(for: connection)
    case .welcomeDeposited(let locator):
      try completeWelcomeDeposit(locator, for: connection)
    case .ok:
      try completeOK(for: connection)
    case .coordinatorReceipt(let receipt):
      try completeSubmission(receipt, for: connection)
    case .coordinatorCandidates(let candidates):
      try completeCoordinatorFetch(candidates, for: connection)
    case .error:
      guard case .effect(let effect)? = connection.awaiting, effect.isLive else {
        throw RelayError.protocolError
      }
      connection.awaiting = nil
      connection.finishLive(effect)
    case .ignored:
      throw RelayError.protocolError
    case .welcomeDrop, .welcomeMissing:
      throw RelayError.protocolError
    case .compatible, .incompatible, .challenge, .registrationChallenge, .registered,
      .replaced, .coordinatorKey:
      break
    }
    sendNext(connection)
  }

  /// A signal has no sequence, so its request id is one digest of the group
  /// and the ciphertext, as in `pigeon-client`, which keeps it inside the
  /// core's 128-byte request id cap. Nothing on the relay waits for the outcome.
  static func signalRequestID(_ ciphertext: Data, coordinationID: Data) -> String {
    "relay-group-signal-" + Data(SHA256.hash(data: coordinationID + ciphertext)).hexEncoded
  }
}

extension GroupRelayTransport {
  private func consume(_ entries: [GroupRelayProtocol.Entry], for connection: Connection) throws {
    var lastSequence: UInt64?
    for entry in entries {
      let requestID = "relay-group-\(connection.group.coordinationID.hexEncoded)-\(entry.sequence)"
      switch onMessage?(entry.ciphertext, requestID) {
      case .accepted, .rejected:
        break
      case .retry, .none:
        throw RelayError.protocolError
      }
      lastSequence = entry.sequence
    }
    if let lastSequence {
      connection.scheduleNextMessagePage(after: lastSequence)
    } else {
      connection.noteEmptyPage()
    }
  }

  private func completeSimpleEffect(for connection: Connection) throws {
    guard case .effect(let effect)? = connection.awaiting,
      case .append = effect.action
    else { throw RelayError.protocolError }
    connection.awaiting = nil
    guard onEffectDelivered?(effect.id) == true else {
      connection.awaiting = .effect(effect)
      throw RelayError.protocolError
    }
  }

  private func completeWelcomeDeposit(_ locator: Data, for connection: Connection) throws {
    guard case .effect(let effect)? = connection.awaiting,
      case .welcomeDeposit(let deposit) = effect.action, deposit.locator == locator
    else { throw RelayError.protocolError }
    connection.awaiting = nil
    guard onEffectDelivered?(effect.id) == true else {
      connection.awaiting = .effect(effect)
      throw RelayError.protocolError
    }
  }

  private func completeOK(for connection: Connection) throws {
    guard let awaiting = connection.awaiting else { throw RelayError.protocolError }
    switch awaiting {
    case .effect(let effect) where effect.isLive:
      connection.awaiting = nil
      connection.finishLive(effect)
      return
    case .effect(let effect):
      guard case .control = effect.action else { throw RelayError.protocolError }
    case .advance:
      break
    case .fetchMessages, .fetchCoordinator:
      throw RelayError.protocolError
    }
    connection.awaiting = nil
    if case .effect(let effect) = awaiting,
      onEffectDelivered?(effect.id) != true
    {
      connection.awaiting = awaiting
      throw RelayError.protocolError
    }
  }

  private func completeSubmission(
    _ receipt: GroupRelayProtocol.CoordinatorReceipt,
    for connection: Connection
  ) throws {
    guard case .effect(let effect)? = connection.awaiting,
      case .coordinatorSubmission(let submission) = effect.action
    else { throw RelayError.protocolError }
    let accepted =
      onCoordinatorCandidate?(
        receipt.publicValue, submission.candidate, "\(effect.id):receipt") == true
    guard accepted else {
      try fetchCandidatesOrderedFirst(before: receipt, submitted: effect, for: connection)
      return
    }
    guard
      connection.confirmAuthorizationIfRequired({
        onAuthenticated?(connection.group.groupID, connection.group.capabilityID) == true
      })
    else {
      throw RelayError.protocolError
    }
    connection.awaiting = nil
    guard onEffectDelivered?(effect.id) == true else {
      connection.awaiting = .effect(effect)
      throw RelayError.protocolError
    }
  }

  /// When another admin's candidate was ordered first, the receipt does not
  /// follow the core's last one and the core refuses it. The relay has stored
  /// the submission, so the core forgets it, and the session fetches every
  /// candidate after the core's last receipt, this one included, next.
  private func fetchCandidatesOrderedFirst(
    before receipt: GroupRelayProtocol.CoordinatorReceipt,
    submitted effect: GroupRelayEffect,
    for connection: Connection
  ) throws {
    let last = connection.group.coordinatorSequence
    guard receipt.sequence > last, receipt.sequence - last > 1 else {
      throw RelayError.protocolError
    }
    connection.awaiting = nil
    guard onEffectDelivered?(effect.id) == true else {
      connection.awaiting = .effect(effect)
      throw RelayError.protocolError
    }
    connection.queue.insert(.fetchCoordinator(last), at: 0)
  }

  private func completeCoordinatorFetch(
    _ candidates: [GroupRelayProtocol.CoordinatorCandidate],
    for connection: Connection
  ) throws {
    guard let awaiting = connection.awaiting else { throw RelayError.protocolError }
    switch awaiting {
    case .fetchCoordinator:
      break
    case .effect(let effect):
      guard case .coordinatorFetch = effect.action else { throw RelayError.protocolError }
    case .fetchMessages, .advance:
      throw RelayError.protocolError
    }
    for value in candidates {
      let requestID =
        "relay-coordinator-"
        + "\(value.receipt.coordinationID.hexEncoded)-\(value.receipt.sequence)"
      guard onCoordinatorCandidate?(value.receipt.publicValue, value.candidate, requestID) == true
      else { throw RelayError.protocolError }
    }
    if case .effect(let effect) = awaiting,
      onEffectDelivered?(effect.id) != true
    {
      throw RelayError.protocolError
    }
    connection.awaiting = nil
    if let last = candidates.last?.receipt.sequence {
      connection.queue.insert(.fetchCoordinator(last), at: 0)
    } else if connection.access == .catchUp {
      // The log holds no commit that replaces this capability yet:
      // reconnect after the backoff and read it again.
      throw RelayError.protocolError
    }
  }
}
