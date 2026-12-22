import PigeonFFI
import XCTest

@testable import Pigeon

extension MLSRelayIntegrationTests {
  private func deliverToGroup(
    _ sent: PigeonCoreOutput, to recipient: SessionManager, id: String
  ) throws {
    let encrypted = try XCTUnwrap(sent.outbound.first { $0.kind == .groupMessage })
    guard case .append(let append) = try encrypted.relayAction() else {
      return XCTFail("Expected relay append")
    }
    XCTAssertEqual(recipient.consumeGroupRelayMessage(append.ciphertext, requestID: id), .accepted)
  }

  private func reactions(on messageID: String, in manager: SessionManager, group: Data)
    -> [Data: String]?
  {
    manager.groupConversations[group]?.messages.first { $0.id == messageID }?.reactions
  }

  func testGroupReactionShowsForSenderAndMemberAndTappingItAgainRemovesIt() throws {
    let owner = try launch(seed: 87)
    let bob = try launch(seed: 88)
    defer {
      wipeStoreFamily(owner.store)
      wipeStoreFamily(bob.store)
    }
    try formGroup(owner: owner.manager, members: [bob.manager], coordinator: TestCoordinator())
    let group = try XCTUnwrap(owner.manager.groups.first)
    try deliverToGroup(
      owner.manager.sendGroupMessage("Lunch?", in: group, replyToMessageID: nil, linkPreview: nil),
      to: bob.manager, id: "lunch")
    let question = try XCTUnwrap(bob.manager.groupConversations[group.groupID]?.messages.last)
    let bobID = bob.manager.myID

    let liked = try bob.manager.toggleGroupReaction("👍", to: question, in: group.groupID)
    XCTAssertEqual(reactions(on: question.id, in: bob.manager, group: group.groupID), [bobID: "👍"])
    try deliverToGroup(liked, to: owner.manager, id: "like")
    XCTAssertEqual(
      reactions(on: question.id, in: owner.manager, group: group.groupID), [bobID: "👍"])

    let removed = try bob.manager.toggleGroupReaction("👍", to: question, in: group.groupID)
    XCTAssertEqual(reactions(on: question.id, in: bob.manager, group: group.groupID), [:])
    try deliverToGroup(removed, to: owner.manager, id: "unlike")
    XCTAssertEqual(reactions(on: question.id, in: owner.manager, group: group.groupID), [:])
  }
}
