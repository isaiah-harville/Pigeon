import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

extension MLSRelayIntegrationTests {
  /// Carol removes her chat with the group's only admin and leaves anyway.
  /// Her self-remove proposal is a group relay entry; the owner reads it from
  /// the group, commits it, and every member sees her go.
  func testAMemberWithNoChatToAnAdminLeavesThroughTheGroupRelay() throws {
    let owner = try launch(seed: 81)
    let bob = try launch(seed: 82)
    let carol = try launch(seed: 83)
    defer {
      wipeStoreFamily(owner.store)
      wipeStoreFamily(bob.store)
      wipeStoreFamily(carol.store)
    }
    let coordinator = try TestCoordinator()
    try formGroup(
      owner: owner.manager, members: [bob.manager, carol.manager], coordinator: coordinator)
    let ownerContact = try XCTUnwrap(
      carol.manager.contacts.first { $0.id == owner.manager.myMemberID })
    carol.manager.removeContact(ownerContact)

    try carol.manager.changeGroupPolicy(
      .memberLeft, in: try XCTUnwrap(carol.manager.groups.first), subjectIdentity: Data(),
      stringValue: "", boolValue: false)

    XCTAssertEqual(carol.manager.groups.first?.localLeavePending, true)
    let entry = try XCTUnwrap(
      try XCTUnwrap(carol.manager.coreClient).stateSnapshot().pendingOutbound.first {
        $0.kind == .groupMessage
      })
    guard case .append(let append) = try entry.relayAction() else {
      return XCTFail("Expected a group relay append")
    }
    XCTAssertEqual(
      bob.manager.consumeGroupRelayMessage(append.ciphertext, requestID: "relay-group-bob-leave"),
      .accepted)
    XCTAssertEqual(
      owner.manager.consumeGroupRelayMessage(
        append.ciphertext, requestID: "relay-group-owner-leave"),
      .accepted)
    let (receipt, submission) = try order(owner.manager, through: coordinator)
    for (peer, label) in [(bob.manager, "bob"), (carol.manager, "carol")] {
      XCTAssertTrue(
        peer.consumeCoordinatorCandidate(
          receipt.publicValue, candidate: submission.candidate, requestID: "leave-\(label)"))
    }

    XCTAssertEqual(owner.manager.groups.first?.memberIdentities.count, 2)
    XCTAssertEqual(bob.manager.groups.first?.memberIdentities.count, 2)
    XCTAssertEqual(carol.manager.groups.first?.localLeavePending, false)
  }
}
