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

  func testAGroupSaysThatSomeonesAppIsTooOldForIt() async throws {
    let ada = try await launch("Ada") { $0.linksDevices = true }
    let bob = try await launch("Bob") { $0.linksDevices = true }
    let carol = try await launch("Carol")
    try await waitUntil("every mailbox authenticated") {
      [ada, bob, carol].allSatisfy { $0.relayLinkState == .online }
    }
    for peer in [bob, carol] { try await pair(requester: peer, accepter: ada) }
    try await ada.createGroup(
      name: "Birds", memberIDs: [try XCTUnwrap(bob.myMemberID)], relayURL: relayURL)
    try await waitUntil("Bob joins a group that holds people") {
      bob.groups.first?.holdsPeople == true && ada.pendingGroupRegistrationIDs.isEmpty
    }

    let invitee = try XCTUnwrap(carol.myMemberID)
    try ada.changeGroup(try XCTUnwrap(ada.groups.first), .add(invitee))
    func refused(_ session: SessionManager) -> [Data] {
      guard let group = session.groups.first else { return [] }
      let entries = session.groupConversations[group.groupID]?.messages ?? []
      return entries.compactMap { entry in
        guard case .status(let status) = entry.content else { return nil }
        return status.inviteeWithOldApp(notIn: group)
      }
    }
    try await waitUntil("Ada hears why", timeout: Self.upgrading) { refused(ada) == [invitee] }
    XCTAssertEqual(refused(bob), [])

    let draft = ada.newGroupDraft(from: try XCTUnwrap(ada.groups.first), adding: invitee)
    XCTAssertEqual(draft.missing, [])
    try await ada.createGroup(name: draft.name, memberIDs: draft.members, relayURL: relayURL)
    try await waitUntil("Carol is in the new group") {
      carol.groups.first?.members.contains(carol.myID) == true
    }
    XCTAssertEqual(ada.groups.last?.holdsPeople, false)
  }
}
