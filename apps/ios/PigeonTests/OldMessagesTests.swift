import PigeonClientSDK
import XCTest

@testable import Pigeon

/// Old messages that go from one of the user's devices to another.
extension SessionEngineTests {
  private static let iPad = String(repeating: "1d", count: HistoryMessageRef.memberIDBytes)

  private func makeLinked(linkedBy linker: String?) async throws -> Fixture {
    let alice = try makeLocked()
    alice.manager.linksDevices = true
    try await alice.manager.attachStore(alice.store)
    alice.state.linkedDevices = [
      LinkedDevice(device: Self.iPad, name: "iPad", linkedBy: nil, isThisDevice: false),
      LinkedDevice(
        device: alice.manager.memberID.hexEncoded, name: "Phone", linkedBy: linker,
        isThisDevice: true),
    ]
    if linker == nil { alice.state.linkedDevices.reverse() }
    alice.manager.absorbEngineEvents()
    return alice
  }

  func testOnlyTheCodeThatWasShownApproves() async throws {
    let alice = try await makeLinked(linkedBy: nil)
    XCTAssertFalse(alice.manager.canAskForOldMessages, "no older device has them")
    alice.state.approvals = [
      DeviceApproval(
        device: Self.iPad, name: "iPad", model: "iPad", askedAtMs: 0, code: "2222",
        status: .waiting)
    ]
    alice.manager.absorbEngineEvents()
    XCTAssertEqual(alice.manager.oldMessages.unanswered.map(\.device), [Self.iPad])
    XCTAssertFalse(alice.manager.approveOldMessages(for: Self.iPad, code: "1111"))
    XCTAssertTrue(alice.manager.oldMessages.transfers.isEmpty)

    XCTAssertTrue(alice.manager.declineOldMessages(for: Self.iPad))
    XCTAssertTrue(alice.manager.oldMessages.unanswered.isEmpty)
    XCTAssertEqual(alice.manager.oldMessages.approvals.count, 1, "the user can still say yes")

    XCTAssertTrue(alice.manager.approveOldMessages(for: Self.iPad, code: "2222"))
    XCTAssertTrue(alice.manager.oldMessages.approvals.isEmpty)
    XCTAssertNotNil(alice.manager.oldMessages.transfer(.sending, with: Self.iPad))
  }

  func testOldMessagesShowInTheirChatOnceTheyArrive() async throws {
    let alice = try await makeLinked(linkedBy: Self.iPad)
    let bob = try await addPeer("Bob", to: alice)
    XCTAssertTrue(alice.manager.askForOldMessages())
    XCTAssertEqual(alice.state.askedAs, [alice.manager.myName])
    XCTAssertEqual(alice.manager.oldMessages.codes.map(\.name), ["iPad"])

    alice.state.history.sync(
      "long ago", from: bob.id.hexEncoded,
      in: .direct(person: .device(memberId: bob.id.hexEncoded)), me: alice.state.memberID)
    alice.state.emit(.person(event: .historyTransferred(transfer: HistoryTransfer(
      device: Self.iPad, direction: .receiving, messages: 1, isFinished: true))))
    alice.manager.absorbEngineEvents()
    for _ in 0..<200 where alice.manager.messages(with: bob).isEmpty {
      try await Task.sleep(for: .milliseconds(20))
    }
    XCTAssertEqual(alice.manager.messages(with: bob).map(\.text), ["long ago"])
    XCTAssertEqual(alice.manager.unreadCount(.direct(bob.id)), 0)
  }

  /// Carol accepts only after her old messages came.
  func testOldMessagesOfALaterContactAreInTheChatList() async throws {
    let alice = try await makeLinked(linkedBy: Self.iPad)
    let carol = try await addPeer("Carol", to: alice)
    let onIPad = try XCTUnwrap(alice.state.contacts[carol.id.hexEncoded])
    alice.state.contacts[carol.id.hexEncoded] = nil
    alice.manager.contacts = []
    alice.manager.activeConversationIDs = []
    alice.state.history.sync(
      "long ago", from: carol.id.hexEncoded,
      in: .direct(person: .device(memberId: carol.id.hexEncoded)), me: alice.state.memberID)
    try await alice.manager.showImportedHistory()
    XCTAssertEqual(alice.manager.restoredChats.count, 1)

    alice.state.contacts[carol.id.hexEncoded] = onIPad
    alice.state.emit(.person(event: .ownDevice(
      device: Self.iPad, conversationId: carol.id.hexEncoded, action: .accepted(name: "Carol"))))
    alice.manager.absorbEngineEvents()
    XCTAssertEqual(alice.manager.chatContacts.map(\.id), [carol.id])
    XCTAssertTrue(alice.manager.restoredChats.isEmpty)
  }

  func testAPhoneThatNobodyLinkedHasNobodyToAsk() async throws {
    let alice = try await makeFixture()
    XCTAssertFalse(alice.manager.canAskForOldMessages)
  }
}
