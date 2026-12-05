import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

@MainActor
final class GroupRelayConnectionTests: XCTestCase {
  func testAuthorizationConfirmationSurvivesReentrantReconfigure() {
    let connection = GroupRelayConnection(group: group(coordinatorSequence: 0))
    var confirmations = 0

    XCTAssertTrue(
      connection.confirmAuthorizationIfRequired {
        confirmations += 1
        connection.authorization.requireConfirmation()
        return true
      })
    XCTAssertTrue(
      connection.confirmAuthorizationIfRequired {
        XCTFail("confirmed twice")
        return true
      })
    XCTAssertEqual(confirmations, 1)
  }

  func testRejectedAuthorizationConfirmationIsRetriedOnNextConnect() {
    let connection = GroupRelayConnection(group: group(coordinatorSequence: 0))

    XCTAssertFalse(connection.confirmAuthorizationIfRequired { false })
    XCTAssertTrue(connection.authorization.needsConfirmation)
    XCTAssertTrue(connection.confirmAuthorizationIfRequired { true })
    XCTAssertFalse(connection.authorization.needsConfirmation)
  }

  func testInitialFetchUsesDurableCoordinatorCursor() {
    let connection = GroupRelayConnection(group: group(coordinatorSequence: 7))

    connection.scheduleFetchesIfNeeded()

    XCTAssertEqual(connection.queue, [.fetchMessages, .fetchCoordinator(7)])
  }

  func testWakeSchedulesBothMessageAndCoordinatorFetches() {
    let connection = GroupRelayConnection(group: group(coordinatorSequence: 4))
    connection.fetchedAfterConnect = true
    connection.noteWake()

    connection.scheduleFetchesIfNeeded()

    XCTAssertEqual(connection.queue, [.fetchMessages, .fetchCoordinator(4)])
  }

  func testDurableCoordinatorFetchEffectCompletesUsingReceiptSequence() throws {
    let connection = GroupRelayConnection(group: group(coordinatorSequence: 12))
    let effect = GroupRelayEffect(
      id: "fetch-epochs",
      action: .coordinatorFetch(
        PigeonGroupCoordinatorFetch(
          coordinationID: connection.group.coordinationID,
          groupID: connection.group.groupID, fromEpoch: 3, throughEpoch: 9)))
    connection.awaiting = .effect(effect)
    let transport = GroupRelayTransport(signer: { _, _ in Data() })
    var delivered: [String] = []
    transport.onEffectDelivered = {
      delivered.append($0)
      return true
    }

    let data = try transport.data(for: .effect(effect), connection: connection)
    let wire = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
    XCTAssertEqual(wire["after_sequence"] as? UInt64, 12)

    try transport.handle(.coordinatorCandidates([]), for: connection)
    XCTAssertNil(connection.awaiting)
    XCTAssertEqual(delivered, ["fetch-epochs"])
  }

  func testMessagePagesAdvanceAndContinueUntilEmpty() throws {
    let connection = GroupRelayConnection(group: group(coordinatorSequence: 0))
    connection.awaiting = .fetchMessages
    let transport = GroupRelayTransport(signer: { _, _ in Data() })
    transport.onMessage = { _, _ in .accepted }

    try transport.handle(
      .entries([.init(sequence: 5, ciphertext: Data([1]), timestamp: 1)]),
      for: connection)
    XCTAssertEqual(connection.queue, [.advance(5), .fetchMessages])
    connection.queue.removeFirst()
    connection.queue.removeFirst()
    connection.awaiting = .fetchMessages
    try transport.handle(.entries([]), for: connection)
    XCTAssertTrue(connection.queue.isEmpty)
  }

  func testTerminalRejectionAdvancesButTransientFailureRetries() throws {
    let first = GroupRelayConnection(group: group(coordinatorSequence: 0))
    first.awaiting = .fetchMessages
    let transport = GroupRelayTransport(signer: { _, _ in Data() })
    transport.onMessage = { _, _ in .rejected }
    try transport.handle(
      .entries([.init(sequence: 8, ciphertext: Data([0]), timestamp: 1)]),
      for: first)
    XCTAssertEqual(first.queue, [.advance(8), .fetchMessages])

    let second = GroupRelayConnection(group: group(coordinatorSequence: 0))
    second.awaiting = .fetchMessages
    transport.onMessage = { _, _ in .retry }
    XCTAssertThrowsError(
      try transport.handle(
        .entries([.init(sequence: 8, ciphertext: Data([0]), timestamp: 1)]),
        for: second))
    XCTAssertTrue(second.queue.isEmpty)
  }

  func testOnlyTheReplacedAnswerOpensACatchUpSession() {
    XCTAssertEqual(GroupRelayAccess(authentication: .ok), .full)
    XCTAssertEqual(GroupRelayAccess(authentication: .replaced), .catchUp)
    XCTAssertNil(GroupRelayAccess(authentication: .error("unauthorized")))
    XCTAssertNil(GroupRelayAccess(authentication: .wake))
  }

  func testReplacedCapabilityReadsOnlyTheCoordinatorLogAndKeepsQueuedEffects() throws {
    let connection = GroupRelayConnection(group: group(coordinatorSequence: 7))
    let append = GroupRelayOperation.effect(
      GroupRelayEffect(
        id: "append",
        action: .append(
          PigeonGroupRelayAppend(
            coordinationID: connection.group.coordinationID, ciphertext: Data([1])))))
    connection.queue = [append]
    connection.access = .catchUp
    let transport = GroupRelayTransport(signer: { _, _ in Data() })
    var applied: [UInt64] = []
    transport.onCoordinatorCandidate = { receipt, _, _ in
      applied.append(receipt.sequence)
      return true
    }

    connection.awaiting = connection.takeNext()
    XCTAssertEqual(connection.awaiting, .fetchCoordinator(7))
    try transport.handle(.coordinatorCandidates([candidate(sequence: 8)]), for: connection)
    XCTAssertEqual(applied, [8])
    connection.awaiting = connection.takeNext()
    XCTAssertEqual(connection.awaiting, .fetchCoordinator(8))
    XCTAssertThrowsError(
      try transport.handle(.coordinatorCandidates([]), for: connection),
      "an empty log reconnects to read it again")
    XCTAssertNil(connection.takeNext(), "no message fetch and no append")
    XCTAssertEqual(connection.queue, [append])

    connection.access = .full
    connection.fetchedAfterConnect = true
    XCTAssertEqual(connection.takeNext(), append)
  }

  func testARefusedReceiptThatFollowsTheCoreKeepsTheSubmission() throws {
    let connection = GroupRelayConnection(group: group(coordinatorSequence: 7))
    let effect = GroupRelayEffect(
      id: "rename",
      action: .coordinatorSubmission(
        PigeonGroupCoordinatorSubmission(
          coordinationID: connection.group.coordinationID, claimedBaseEpoch: 9,
          candidate: Data([2]))))
    connection.awaiting = .effect(effect)
    let transport = GroupRelayTransport(signer: { _, _ in Data() })
    transport.onCoordinatorCandidate = { _, _, _ in false }
    transport.onEffectDelivered = { _ in
      XCTFail("forgot a submission whose receipt the core refused")
      return true
    }

    XCTAssertThrowsError(
      try transport.handle(.coordinatorReceipt(candidate(sequence: 8).receipt), for: connection))
    XCTAssertEqual(connection.awaiting, .effect(effect))
    XCTAssertTrue(connection.queue.isEmpty)
  }

  private func candidate(sequence: UInt64) -> GroupRelayProtocol.CoordinatorCandidate {
    GroupRelayProtocol.CoordinatorCandidate(
      receipt: GroupRelayProtocol.CoordinatorReceipt(
        coordinationID: Data(repeating: 3, count: 32), sequence: sequence,
        priorReceiptHash: Data(repeating: 0, count: 32), claimedBaseEpoch: 9,
        entryHash: Data(repeating: 0, count: 32), signature: Data([1])),
      candidate: Data([2]), timestamp: 1)
  }

  private func group(coordinatorSequence: UInt64) -> PigeonGroupState {
    PigeonGroupState(
      groupID: Data(repeating: 1, count: 32),
      ownerIdentity: Data(repeating: 2, count: 32),
      adminIdentities: [Data(repeating: 2, count: 32)],
      memberIdentities: [Data(repeating: 2, count: 32)],
      name: "Birds", relayURL: "wss://relay.example/group",
      coordinationID: Data(repeating: 3, count: 32), meshEnabled: false,
      epoch: 9, policyRevision: 9, dissolved: false,
      capabilityPublicKey: Data(repeating: 4, count: 32),
      capabilityID: Data(repeating: 5, count: 32),
      coordinatorPublicKey: Data(repeating: 6, count: 32),
      coordinatorSequence: coordinatorSequence)
  }
}
