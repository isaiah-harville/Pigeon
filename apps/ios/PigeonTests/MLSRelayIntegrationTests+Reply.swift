import PigeonFFI
import XCTest

@testable import Pigeon

extension MLSRelayIntegrationTests {
  private func relay(_ sent: PigeonCoreOutput, to recipient: SessionManager, id: String) throws {
    let encrypted = try XCTUnwrap(sent.outbound.first { $0.kind == .groupMessage })
    guard case .append(let append) = try encrypted.relayAction() else {
      return XCTFail("Expected relay append")
    }
    XCTAssertEqual(recipient.consumeGroupRelayMessage(append.ciphertext, requestID: id), .accepted)
  }

  func testGroupReplyCarriesItsTargetAndQuotesIt() throws {
    let owner = try launch(seed: 84)
    let bob = try launch(seed: 85)
    let carol = try launch(seed: 86)
    defer {
      wipeStoreFamily(owner.store)
      wipeStoreFamily(bob.store)
      wipeStoreFamily(carol.store)
    }
    try formGroup(
      owner: owner.manager, members: [bob.manager, carol.manager], coordinator: TestCoordinator())
    let group = try XCTUnwrap(owner.manager.groups.first)
    try relay(
      owner.manager.sendGroupMessage("Lunch?", in: group, replyToMessageID: nil, linkPreview: nil),
      to: bob.manager, id: "reply-1")
    let question = try XCTUnwrap(bob.manager.groupConversations[group.groupID]?.messages.last)

    let bobGroup = try XCTUnwrap(bob.manager.groups.first)
    try relay(
      bob.manager.sendGroupMessage(
        "Yes, noon", in: bobGroup, replyToMessageID: question.id, linkPreview: nil),
      to: owner.manager, id: "reply-2")

    let answer = try XCTUnwrap(owner.manager.groupConversations[group.groupID]?.messages.last)
    XCTAssertEqual(answer.content, .message("Yes, noon", replyToMessageID: question.id))
    XCTAssertEqual(owner.manager.groupQuote(question.id, in: group.groupID), "Lunch?")
  }
}
