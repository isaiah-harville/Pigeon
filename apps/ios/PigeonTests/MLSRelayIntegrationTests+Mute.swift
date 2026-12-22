import PigeonFFI
import XCTest

@testable import Pigeon

extension MLSRelayIntegrationTests {
  private func relayCiphertext(_ sent: PigeonCoreOutput) throws -> Data {
    let encrypted = try XCTUnwrap(sent.outbound.first { $0.kind == .groupMessage })
    guard case .append(let append) = try encrypted.relayAction() else {
      XCTFail("Expected relay append")
      throw RelayError.protocolError
    }
    return append.ciphertext
  }

  func testGroupMessageRaisesABannerUnlessTheGroupIsMuted() throws {
    let owner = try launch(seed: 81)
    let bob = try launch(seed: 82)
    let carol = try launch(seed: 83)
    defer {
      wipeStoreFamily(owner.store)
      wipeStoreFamily(bob.store)
      wipeStoreFamily(carol.store)
    }
    try formGroup(
      owner: owner.manager, members: [bob.manager, carol.manager], coordinator: TestCoordinator())
    let group = try XCTUnwrap(owner.manager.groups.first)
    let chat = ConversationID.group(group.groupID)
    var notifications = 0
    bob.manager.onIncomingNotification = { notifications += 1 }

    let first = try owner.manager.sendGroupMessage(
      "Lunch?", in: group, replyToMessageID: nil, linkPreview: nil)
    XCTAssertEqual(
      bob.manager.consumeGroupRelayMessage(try relayCiphertext(first), requestID: "g-1"),
      .accepted)

    XCTAssertEqual(bob.manager.banner?.title, group.name)
    XCTAssertEqual(bob.manager.unreadCount(chat), 1)

    bob.manager.dismissBanner()
    bob.manager.mute(chat, for: .oneWeek)
    bob.manager.presenter.setAppActive(false)
    let second = try owner.manager.sendGroupMessage(
      "Anyone?", in: group, replyToMessageID: nil, linkPreview: nil)
    XCTAssertEqual(
      bob.manager.consumeGroupRelayMessage(try relayCiphertext(second), requestID: "g-2"),
      .accepted)

    XCTAssertNil(bob.manager.banner)
    XCTAssertEqual(notifications, 0)
    XCTAssertEqual(bob.manager.unreadCount(chat), 2)
  }
}
