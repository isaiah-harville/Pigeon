import PigeonClientSDK
import XCTest

@testable import Pigeon

/// Replacing a group of devices with one that holds people.
extension SessionEngineTests {
  private struct Birds {
    let alice: Fixture
    let bob: Contact
    let carol: Contact
    var old: ChatGroup { get throws { try XCTUnwrap(alice.manager.groups.first) } }
    @MainActor var id: String { alice.state.groups[0].groupId }
  }

  private func birds() async throws -> Birds {
    let alice = try await makeFixture()
    alice.manager.linksDevices = true
    let bob = try await addPeer("Bob", to: alice)
    let carol = try await addPeer("Carol", to: alice)
    try await alice.manager.createGroup(
      name: "Birds", memberIDs: [bob.id, carol.id],
      relayURL: try XCTUnwrap(URL(string: "https://relay.example")))
    await alice.bus.settle()
    return Birds(alice: alice, bob: bob, carol: carol)
  }

  func testTheOwnerStartsAnUpgradeSeesWhoItWaitsForAndCanCancel() async throws {
    let birds = try await birds()
    let manager = birds.alice.manager
    XCTAssertFalse(try birds.old.canBeUpgraded)
    birds.alice.state.groupUpgrades[birds.id] = .fake(
      .ready, waitingFor: [birds.carol.id.hexEncoded])
    manager.absorbEngineEvents()
    XCTAssertTrue(try birds.old.canBeUpgraded)
    XCTAssertEqual(manager.waitedFor(try birds.old), ["Carol"])

    try await manager.upgradeGroup(try birds.old)
    XCTAssertTrue(try birds.old.isBeingReplaced)
    XCTAssertEqual(try birds.old.upgrade?.canCancel, true)
    XCTAssertEqual(manager.waitedFor(try birds.old), ["Carol"])
    XCTAssertTrue(try birds.old.isActive(for: manager.myID), "everyone goes on writing here")

    try manager.cancelGroupUpgrade(try birds.old)
    XCTAssertTrue(try birds.old.canBeUpgraded)
  }

  func testAnOldGroupIsReadOnlyAndBothNameEachOtherAndWhoWasLeftOut() async throws {
    let birds = try await birds()
    let manager = birds.alice.manager
    let new = birds.alice.state.finishUpgrade(leavingOut: [birds.carol.id.hexEncoded])
    manager.absorbEngineEvents()

    let old = try birds.old
    let replacement = try XCTUnwrap(manager.groups.last)
    XCTAssertEqual(old.newGroup?.hexEncoded, new)
    XCTAssertEqual(replacement.replacedGroup, old.groupID)
    XCTAssertNil(old.replacedGroup)
    XCTAssertNil(replacement.newGroup)
    for group in [old, replacement] {
      XCTAssertEqual(manager.leftOut(of: group), GroupLeftOut(people: [birds.carol.id]))
    }
    XCTAssertTrue(replacement.isActive(for: manager.myID))
    XCTAssertThrowsError(
      try manager.sendGroupMessage("hello", in: old, replyToMessageID: nil, linkPreview: nil)
    ) { error in
      XCTAssertEqual(error as? SessionManager.GroupMessagingError, .inactiveGroup)
    }
    XCTAssertEqual(old.actions(on: old.roster[1], by: manager.myID, smallest: 1), [])
  }

  func testAnAppThatLinksNoDevicesKeepsItsGroupsAsTheyAre() async throws {
    let birds = try await birds()
    birds.alice.manager.linksDevices = false
    birds.alice.state.groupUpgrades[birds.id] = .fake(.ready)
    birds.alice.manager.absorbEngineEvents()
    XCTAssertNil(try birds.old.upgrade)
    do {
      try await birds.alice.manager.upgradeGroup(try birds.old)
      XCTFail("the app links no devices")
    } catch {}
  }

  func testTheNewGroupIsAsQuietAsTheOldOneUntilTheUserSaysOtherwise() async throws {
    let birds = try await birds()
    let manager = birds.alice.manager
    let old = ConversationID.group(try birds.old.groupID)
    manager.mute(old, for: .always)
    manager.setReadReceipts(false, for: old)
    manager.setPinned(true, old)
    _ = birds.alice.state.finishUpgrade()
    manager.absorbEngineEvents()

    let new = ConversationID.group(try XCTUnwrap(manager.groups.last).groupID)
    XCTAssertTrue(manager.isMuted(new))
    XCTAssertFalse(manager.showsReadReceipts(new))
    XCTAssertTrue(manager.isPinned(new))
    XCTAssertFalse(manager.isPinned(old))

    manager.unmute(new)
    let after = try await birds.alice.relaunched()
    XCTAssertFalse(after.isMuted(new))
    XCTAssertFalse(after.showsReadReceipts(new))
  }

  func testAPersonWhoCameWithAnotherDeviceIsNotLeftOut() {
    let owner: [UInt8: UInt8] = [1: 10, 2: 10, 3: 30, 4: 30]
    let left = GroupLeftOut(
      onlyInOld: [Data([1]), Data([3]), Data([4]), Data([5])], inNew: [Data([2])],
      coming: [Data([5])]
    ) { Data([owner[$0[0]] ?? 0]) }
    XCTAssertEqual(left, GroupLeftOut(people: [Data([3])], devices: [Data([1])]))
    XCTAssertTrue(GroupLeftOut(onlyInOld: [], inNew: [Data([2])], coming: []) { $0 }.isEmpty)
  }

  func testTheQuestionNamesWhomTheUpgradeWaitsFor() {
    XCTAssertTrue(GroupUpgradeText.question(waitingFor: ["Bob", "Carol"]).contains("Bob"))
    XCTAssertFalse(GroupUpgradeText.question(waitingFor: []).contains("waits"))
    XCTAssertNil(GroupUpgradeText.leftOut(people: [], devices: [], limit: 4))
    let many = ["Ann", "Ben", "Cem", "Dan", "Eva"]
    let short = GroupUpgradeText.leftOut(people: many, devices: [], limit: 4)
    XCTAssertEqual(short?.contains("Cem"), true)
    XCTAssertEqual(short?.contains("2 others"), true)
    let all = GroupUpgradeText.leftOut(
      people: many, devices: [], limit: GroupUpgradeText.allNames)
    XCTAssertEqual(all?.contains("Eva"), true)
    XCTAssertNotEqual(
      GroupUpgradeText.replaced(hasNewGroup: true), GroupUpgradeText.replaced(hasNewGroup: false))
  }
}
