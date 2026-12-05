import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

extension MLSRelayIntegrationTests {
  /// Alice (the owner) and Bob (an admin) commit on one epoch and the
  /// coordinator orders Bob's first. Alice's receipt skips Bob's, so her core
  /// refuses it. Her session takes Bob's commit from the log instead of
  /// resubmitting.
  func testAnAdminOrderedSecondTakesTheFirstCommitInsteadOfResubmitting() throws {
    let alice = try launch(seed: 76)
    let bob = try launch(seed: 77)
    let carol = try launch(seed: 78)
    defer {
      wipeStoreFamily(alice.store)
      wipeStoreFamily(bob.store)
      wipeStoreFamily(carol.store)
    }
    let coordinator = try TestCoordinator()
    let group = try formGroup(
      owner: alice.manager, members: [bob.manager, carol.manager], coordinator: coordinator)
    try alice.manager.changeGroupPolicy(
      .adminPromoted, in: group, subjectIdentity: bob.manager.myID, stringValue: "",
      boolValue: false)
    let (promotion, promoted) = try order(alice.manager, through: coordinator)
    XCTAssertTrue(
      bob.manager.consumeCoordinatorCandidate(
        promotion.publicValue, candidate: promoted.candidate, requestID: "promotion"))
    let bobGroup = try XCTUnwrap(bob.manager.groups.first)
    XCTAssertTrue(bobGroup.adminIdentities.contains(bob.manager.myID))

    try alice.manager.changeGroupPolicy(
      .nameChanged, in: try XCTUnwrap(alice.manager.groups.first), subjectIdentity: Data(),
      stringValue: "Swifts", boolValue: false)
    let aliceSubmission = try XCTUnwrap(
      try XCTUnwrap(alice.manager.coreClient).stateSnapshot().pendingOutbound.first {
        $0.kind == .groupCoordinator
      })
    try bob.manager.changeGroupPolicy(
      .adminPromoted, in: bobGroup, subjectIdentity: carol.manager.myID, stringValue: "",
      boolValue: false)
    try order(bob.manager, through: coordinator)

    let restarts = try serveCoordinator(alice.manager, from: coordinator, requests: 12)

    XCTAssertEqual(restarts, 0, "the session restarted to resubmit a receipt the core refuses")
    let aliceGroup = try XCTUnwrap(alice.manager.groups.first)
    XCTAssertTrue(
      aliceGroup.adminIdentities.contains(carol.manager.myID), "the commit ordered first lands")
    XCTAssertEqual(aliceGroup.name, "Birds", "the later commit on the same epoch lost")
    XCTAssertEqual(aliceGroup.coordinatorSequence, 4)
    XCTAssertEqual(aliceGroup.epoch, bob.manager.groups.first?.epoch)
    XCTAssertFalse(
      try XCTUnwrap(alice.manager.coreClient).stateSnapshot().pendingOutbound.contains {
        $0.id == aliceSubmission.id
      }, "the relay stored the submission, so the core forgets it")
  }

  /// Plays the relay for `manager`'s group session: answers each request its
  /// transport sends from `coordinator`, and when a frame fails, puts the
  /// request back and reconnects as the transport's supervisor does. Stops
  /// when the session has nothing to send, or after `requests`. Returns how
  /// many times the session restarted.
  private func serveCoordinator(
    _ manager: SessionManager, from coordinator: TestCoordinator, requests: Int
  ) throws -> Int {
    let transport = manager.makeGroupRelay()
    let connection = GroupRelayConnection(group: try XCTUnwrap(manager.groups.first))
    for item in try XCTUnwrap(manager.coreClient).stateSnapshot().pendingOutbound
    where item.kind == .groupCoordinator {
      connection.queue.append(
        .effect(GroupRelayEffect(id: item.id, action: try item.relayAction())))
    }
    var restarts = 0
    for _ in 0..<requests {
      guard let request = connection.takeNext() else { return restarts }
      connection.awaiting = request
      do {
        try transport.handle(try answer(request, from: coordinator), for: connection)
      } catch {
        restarts += 1
        if let awaiting = connection.awaiting { connection.queue.insert(awaiting, at: 0) }
        connection.awaiting = nil
        connection.fetchedAfterConnect = false
      }
      connection.group = try XCTUnwrap(manager.groups.first)
    }
    return restarts
  }

  private func answer(
    _ request: GroupRelayOperation, from coordinator: TestCoordinator
  ) throws -> GroupRelayProtocol.ServerFrame {
    switch request {
    case .effect(let effect):
      guard case .coordinatorSubmission(let submission) = effect.action else {
        XCTFail("Expected a coordinator submission")
        throw RelayError.protocolError
      }
      return .coordinatorReceipt(try coordinator.order(submission))
    case .fetchCoordinator(let sequence):
      return .coordinatorCandidates(coordinator.candidates(after: sequence))
    case .fetchMessages:
      return .entries([])
    case .advance:
      return .ok
    }
  }
}
