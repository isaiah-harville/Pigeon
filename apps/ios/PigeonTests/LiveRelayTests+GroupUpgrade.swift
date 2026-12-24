import PigeonClientSDK
import XCTest

@testable import Pigeon

/// A group that is replaced once its last member has updated Pigeon.
extension LiveRelayTests {
  private static let upgrading: Duration = .seconds(300)

  func testAGroupIsReplacedOnceEveryMembersAppCanFollow() async throws {
    let ada = try await launch("Ada") { $0.linksDevices = true }
    let bob = try await launch("Bob")
    try await waitUntil("both mailboxes authenticated") {
      ada.relayLinkState == .online && bob.relayLinkState == .online
    }
    try await pair(requester: bob, accepter: ada)
    try await ada.createGroup(
      name: "Birds", memberIDs: [try XCTUnwrap(bob.myMemberID)], relayURL: relayURL)
    try await waitUntil("Bob joins the group") {
      bob.groups.first?.members.contains(bob.myID) == true
        && ada.pendingGroupRegistrationIDs.isEmpty
    }
    let old = try XCTUnwrap(ada.groups.first)
    XCTAssertFalse(old.holdsPeople)
    XCTAssertTrue(old.canBeUpgraded)
    XCTAssertEqual(ada.waitedFor(old), ["Bob"])
    ada.setReadReceipts(false, for: .group(old.groupID))
    try await ada.upgradeGroup(old)
    XCTAssertEqual(ada.groups.first?.upgrade?.canCancel, true)

    bob.linksDevices = true
    try XCTUnwrap(bob.engine).readLinkedDevices()
    bob.absorbEngineEvents()
    let onBob = try XCTUnwrap(bob.groups.first)
    try bob.sendGroupMessage("updated", in: onBob, replyToMessageID: nil, linkPreview: nil)
    try await waitUntil("both are in the new group", timeout: Self.upgrading) {
      [ada, bob].allSatisfy { $0.groups.count == 2 && $0.groups.contains(where: \.isReplaced) }
    }

    for session in [ada, bob] {
      let old = try XCTUnwrap(session.groups.first(where: \.isReplaced))
      let new = try XCTUnwrap(session.groups.first { $0.groupID == old.newGroup })
      XCTAssertEqual(new.replacedGroup, old.groupID)
      XCTAssertEqual(new.name, "Birds")
      XCTAssertEqual(new.people.count, 2)
      XCTAssertFalse(old.isActive(for: session.myID))
      XCTAssertTrue(session.leftOut(of: new).isEmpty)
      XCTAssertEqual(session.showsReadReceipts(.group(new.groupID)), session === bob)
    }
    let new = try XCTUnwrap(bob.groups.first { !$0.isReplaced })
    try bob.sendGroupMessage("in the new one", in: new, replyToMessageID: nil, linkPreview: nil)
    try await waitUntil("Ada reads the new group", timeout: Self.upgrading) {
      self.groupTexts(ada, new.groupID) == ["in the new one"]
    }
    XCTAssertEqual(groupTexts(ada, old.groupID), ["updated"])
  }
}
