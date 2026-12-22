import Foundation
import PigeonClientSDK
import XCTest

@testable import Pigeon

extension SessionEngineTests {
  private var relay: URL { URL(string: "wss://relay.invalid/ws")! }

  private func makeGroup(_ fixture: Fixture) async throws -> (ChatGroup, SessionManager) {
    let peer = try await launchSession(
      identity: IdentityManager(store: InMemoryKeyStore(seed: randomSeed())),
      store: makeLocked().store, bus: fixture.bus)
    fixture.manager.addContact(try contactCard(peer), admission: .verifiedInPerson)
    peer.addContact(try contactCard(fixture.manager), admission: .verifiedInPerson)
    await fixture.bus.settle()
    try await fixture.manager.createGroup(
      name: "Birds", memberIDs: [peer.memberID], relayURL: relay)
    await fixture.bus.settle()
    return (try XCTUnwrap(fixture.manager.groups.first), peer)
  }

  func testAGroupMessageKeepsItsPlaceWhenTheEngineNamesItAndCountsItsReaders() async throws {
    let fixture = try await makeFixture()
    let (group, peer) = try await makeGroup(fixture)

    try fixture.manager.sendGroupMessage(
      "hello", in: group, replyToMessageID: nil, linkPreview: nil)
    await fixture.bus.settle()

    let mine = try XCTUnwrap(sent(fixture.manager, group).first)
    XCTAssertFalse(mine.id.hasPrefix(SessionManager.localGroupEntryPrefix))
    XCTAssertEqual(mine.delivery?.state, .delivered)
    let theirs = try XCTUnwrap(sent(peer, group).first)
    XCTAssertEqual(theirs.id, mine.id)

    try fixture.manager.toggleGroupReaction("👍", to: mine, in: group.groupID)
    await fixture.bus.settle()
    XCTAssertEqual(sent(fixture.manager, group).first?.reactions, [fixture.manager.myID: "👍"])
    XCTAssertEqual(sent(peer, group).first?.reactions, [fixture.manager.myID: "👍"])
  }

  func testAGroupMessageACrashCutOffIsSentOnceAtTheNextUnlock() async throws {
    let fixture = try await makeFixture()
    let (group, peer) = try await makeGroup(fixture)
    let entry = try fixture.manager.recordOutgoing(
      "hello", in: group.groupID, replyToMessageID: nil, linkPreview: nil, attachments: [])
    let id = String(entry.id.dropFirst(SessionManager.localGroupEntryPrefix.count))
    _ = try fixture.engine.sendGroupMessage(
      groupId: group.groupID.hexEncoded, text: "hello", attachments: [], linkPreview: nil,
      replyTo: nil, id: id)

    let relaunched = try await fixture.relaunched()
    await fixture.bus.settle()

    XCTAssertEqual(sent(relaunched, group).map(\.content), [entry.content])
    XCTAssertEqual(sent(relaunched, group).first?.delivery?.state, .delivered)
    XCTAssertEqual(sent(peer, group).count, 1)
  }

  func testAGroupMessageTheEngineRefusesLeavesNoCopy() async throws {
    let fixture = try await makeFixture()
    let (group, _) = try await makeGroup(fixture)
    fixture.engine.refusal = .Refused(message: "a change is pending")
    XCTAssertThrowsError(
      try fixture.manager.sendGroupMessage(
        "hello", in: group, replyToMessageID: nil, linkPreview: nil))
    XCTAssertTrue(sent(fixture.manager, group).isEmpty)
  }

  func testBlankMessagesAndGroupsLeftAreRefused() async throws {
    let fixture = try await makeFixture()
    let (group, _) = try await makeGroup(fixture)
    XCTAssertThrowsError(
      try fixture.manager.sendGroupMessage(
        " \n", in: group, replyToMessageID: nil, linkPreview: nil)
    ) { error in
      XCTAssertEqual(error as? SessionManager.GroupMessagingError, .invalidMessage)
    }
    try fixture.manager.changeGroup(group, .dissolve)
    let dissolved = try XCTUnwrap(fixture.manager.groups.first)
    XCTAssertThrowsError(
      try fixture.manager.sendGroupMessage(
        "hello", in: dissolved, replyToMessageID: nil, linkPreview: nil)
    ) { error in
      XCTAssertEqual(error as? SessionManager.GroupMessagingError, .inactiveGroup)
    }
  }

  func testAGroupNeedsMembersWhoseChatsAreOpen() async throws {
    let fixture = try await makeFixture()
    var contact = try await addPeer("Bob", to: fixture)
    contact.hasOpenChat = false
    fixture.manager.contacts = [contact]
    do {
      try await fixture.manager.createGroup(
        name: "Birds", memberIDs: [contact.id], relayURL: relay)
      XCTFail("Bob cannot be invited yet")
    } catch {
      XCTAssertEqual(error as? SessionManager.GroupCreationError, .unreachableMember)
    }
  }

  func testARelayWithAnotherCoordinatorIsNamedAndOnlyAdminsRecover() async throws {
    let fixture = try await makeFixture()
    let (group, peer) = try await makeGroup(fixture)
    let next = try XCTUnwrap(URL(string: "wss://next.invalid/ws"))
    fixture.engine.refusal = .Refused(message: "another coordinator")
    do {
      try await fixture.manager.changeGroupRelay(group, to: next)
      XCTFail("the relay signs with another key")
    } catch {
      XCTAssertEqual(error as? SessionManager.GroupRecoveryError, .coordinatorMismatch)
    }
    do {
      try await peer.recoverGroup(try XCTUnwrap(peer.groups.first), using: next)
      XCTFail("a member who is no admin")
    } catch {
      XCTAssertEqual(error as? SessionManager.GroupRecoveryError, .unauthorized)
    }
  }

  func testAGroupMessageRaisesABannerUnlessTheGroupIsMuted() async throws {
    let fixture = try await makeFixture()
    let (group, peer) = try await makeGroup(fixture)
    fixture.manager.dismissBanner()
    let theirs = try XCTUnwrap(peer.groups.first)
    try peer.sendGroupMessage("one", in: theirs, replyToMessageID: nil, linkPreview: nil)
    await fixture.bus.settle()
    XCTAssertNotNil(fixture.manager.banner)

    fixture.manager.dismissBanner()
    fixture.manager.mute(.group(group.groupID), for: .always)
    try peer.sendGroupMessage("two", in: theirs, replyToMessageID: nil, linkPreview: nil)
    await fixture.bus.settle()
    XCTAssertNil(fixture.manager.banner)
  }

  private func sent(_ manager: SessionManager, _ group: ChatGroup) -> [GroupChatEntry] {
    (manager.groupConversations[group.groupID]?.messages ?? []).filter { entry in
      if case .message = entry.content { return true }
      return false
    }
  }
}
