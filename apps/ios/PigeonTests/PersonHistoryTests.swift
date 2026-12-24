import PigeonClientSDK
import XCTest

@testable import Pigeon

/// History can know that two devices are one person's before this phone's
/// client does, from another of the user's devices.
extension SessionEngineTests {
  func testRemovingOneOfTwoContactsKeepsTheOthersMessages() async throws {
    let alice = try await makeFixture()
    let (phone, tablet) = try await twoContacts(alice)
    XCTAssertTrue(alice.manager.persist())
    for contact in [phone, tablet] {
      alice.state.history.link(contact.id.hexEncoded, to: Self.person.hexEncoded)
    }
    let after = try await alice.relaunched()
    let kept = after.messages(with: phone)
    XCTAssertFalse(kept.isEmpty)
    XCTAssertFalse(after.messages(with: tablet).isEmpty)

    XCTAssertTrue(after.removeContact(tablet))
    XCTAssertEqual(after.messages(with: phone), kept)
    let again = try await alice.relaunched()
    XCTAssertEqual(again.messages(with: phone), kept)
    XCTAssertTrue(again.messages(with: tablet).isEmpty)
    XCTAssertTrue(again.restoredChats.isEmpty)
  }

  func testSyncedReadMarksDoNotReadTheOtherChatOfAPerson() async throws {
    let alice = try await makeFixture()
    let (phone, tablet) = try await twoContacts(alice)
    let later = Int64(Date().timeIntervalSince1970 * 1_000) + 1_000
    let chat = HistoryConversation.direct(person: .account(accountId: Self.person.hexEncoded))
    alice.state.history.readUpTo[chat] = later
    XCTAssertTrue(alice.manager.persist())
    for contact in [phone, tablet] {
      alice.state.history.link(contact.id.hexEncoded, to: Self.person.hexEncoded)
    }
    try await alice.manager.showImportedHistory()
    XCTAssertEqual(alice.manager.unreadCount(.direct(tablet.id)), 1)
    XCTAssertEqual(alice.manager.unreadCount(.direct(phone.id)), 0)

    alice.state.link([phone.id.hexEncoded, tablet.id.hexEncoded], as: Self.person.hexEncoded)
    alice.manager.absorbEngineEvents()
    XCTAssertEqual(alice.manager.unreadCount(.direct(Self.person)), 2)
    try await alice.manager.showImportedHistory()
    XCTAssertGreaterThan(alice.manager.unreadCount(.direct(Self.person)), 0)
  }

  func testOldMessagesWithAPersonStandInTheChatOfTheAddedContact() async throws {
    let alice = try await makeFixture()
    let peer = try await makeFixture()
    peer.manager.setMyName("Bob")
    let bob = peer.manager.memberID
    let chat = HistoryConversation.direct(person: .account(accountId: Self.person.hexEncoded))
    let me = alice.manager.memberID.hexEncoded
    alice.state.history.link(bob.hexEncoded, to: Self.person.hexEncoded)
    alice.state.history.sync("old", from: bob.hexEncoded, in: chat, me: me)
    alice.state.history.sync("old answer", from: me, in: chat, me: me)
    let card = try contactCard(peer.manager)
    alice.state.history.people = [
      HistoryContact(
        person: .account(accountId: Self.person.hexEncoded), name: "Bob",
        card: Data(base64Encoded: card.encoded()) ?? Data(),
        blocked: false, vouchedDirectory: nil, vouchedAccount: nil)
    ]
    try await alice.manager.showImportedHistory()
    let old = try XCTUnwrap(alice.manager.restoredChats.first)
    XCTAssertEqual(old.conversation, .direct(Self.person))

    XCTAssertTrue(alice.manager.addContact(from: old))
    func verify(_ manager: SessionManager) throws {
      let contact = try XCTUnwrap(manager.contacts.first)
      XCTAssertEqual(contact.id, bob)
      XCTAssertEqual(manager.messages(with: contact).map(\.text), ["old", "old answer"])
      XCTAssertTrue(manager.restoredChats.isEmpty)
      XCTAssertEqual(manager.unreadCount(.direct(bob)), 0)
    }
    try verify(alice.manager)
    try await alice.manager.showImportedHistory()
    try verify(alice.manager)
    try verify(try await alice.relaunched())
  }

  func testMergingWithAnEphemeralChatSaysSoOnce() async throws {
    let alice = try await makeFixture()
    let (phone, tablet) = try await twoContacts(alice)
    alice.manager.setEphemeral(true, for: tablet)
    alice.state.link([phone.id.hexEncoded, tablet.id.hexEncoded], as: Self.person.hexEncoded)
    alice.manager.absorbEngineEvents()
    let lines = alice.manager.messages(with: bobNow(alice)).map(\.text)
    XCTAssertEqual(lines.last, "Ephemeral enabled")
    try alice.manager.moveChat(from: phone.id, to: Self.person)
    try alice.manager.moveChat(from: tablet.id, to: Self.person)
    let bob = bobNow(alice)
    XCTAssertTrue(alice.manager.isEphemeral(bob))
    XCTAssertEqual(alice.manager.messages(with: bob).map(\.text), lines)
  }
}
