import Foundation
import PigeonClientSDK

@testable import Pigeon

/// A relay that every session in a test shares. It holds what a client cannot
/// take until that client is running.
@MainActor
final class TestBus {
  private static let maximumRounds = 200
  private var sessions: [SessionManager] = []
  private var clients: [String: FakeClientState] = [:]
  private var mailboxes: [String: [FakeDelivery]] = [:]
  private(set) var engines: [String: FakeEngine] = [:]

  /// Opens `session`'s engine on the state its last run left.
  func engine(for session: SessionManager) -> FakeEngine {
    let member = session.myID.hexEncoded
    for earlier in sessions where earlier !== session && earlier.myID == session.myID {
      earlier.releaseEngine()
    }
    sessions.removeAll { $0 === session || $0.myID == session.myID }
    sessions.append(session)
    let state =
      clients[member]
      ?? FakeClientState(
        memberID: member, name: session.myName, relays: AppState.usable(RelaySettings.urls()))
    clients[member] = state
    let engine = FakeEngine(state: state)
    engines[member] = engine
    return engine
  }

  func state(of session: SessionManager) -> FakeClientState { clients[session.myID.hexEncoded]! }

  /// The app was terminated.
  func disconnect(_ session: SessionManager) {
    session.releaseEngine()
    sessions.removeAll { $0 === session }
  }

  /// Carries everything sent so far, and what that makes others send, until
  /// nothing is left to do.
  func settle() async {
    for _ in 0..<Self.maximumRounds {
      for session in sessions { await session.connections?.settle() }
      let moved = carry()
      var recorded = false
      for session in sessions {
        guard let engine = session.engine else { continue }
        let waiting = (try? engine.nextEvent()) != nil
        session.absorbEngineEvents()
        recorded = recorded || (waiting && session.isPersistenceHealthy)
      }
      if !moved, !recorded { return }
    }
  }

  private func carry() -> Bool {
    var moved = false
    for (member, client) in clients where engines[member]?.isStarted() == true {
      for delivery in client.outbox {
        if let id = delivery.messageID { client.emit(.sent(messageId: id)) }
        mailboxes[delivery.to, default: []].append(delivery)
        moved = true
      }
      client.outbox = []
      for delivery in mailboxes.removeValue(forKey: member) ?? [] {
        guard let sender = clients[delivery.from] else { continue }
        client.receive(delivery, sender: sender.reference, relays: sender.relays)
        moved = true
      }
    }
    return moved
  }
}
