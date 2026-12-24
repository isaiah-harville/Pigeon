import PigeonClientSDK
import XCTest

@testable import Pigeon

/// Chats of people who link a second device.
extension SessionEngineTests {
  static let person = Data(repeating: 0x5A, count: 32)
  static let tablet = Data(repeating: 0x7B, count: HistoryMessageRef.memberIDBytes)

  /// Two contacts of whom the user learns that they are one person.
  func twoContacts(_ alice: Fixture) async throws -> (phone: Contact, tablet: Contact) {
    let phone = try await addPeer("Bob", to: alice)
    let tablet = try await addPeer("Bob's tablet", to: alice)
    alice.manager.renameContact(phone, to: "Bobby")
    for (contact, text) in [(phone, "to the phone"), (tablet, "to the tablet")] {
      alice.manager.send(text, to: contact)
      await alice.bus.settle()
      let sent = try XCTUnwrap(alice.manager.messages(with: contact).last)
      alice.manager.conversationStore.mutate(messageID: sent.id, contactID: contact.id) { row in
        row.readAt = Date(timeIntervalSince1970: 1_000)
      }
    }
    alice.state.emit(message("unread", from: tablet.id, in: tablet.id))
    alice.manager.absorbEngineEvents()
    alice.state.emit(message("read", from: phone.id, in: phone.id))
    alice.manager.absorbEngineEvents()
    alice.manager.markRead(.direct(phone.id))
    alice.manager.mute(.direct(phone.id), for: .always)
    alice.manager.setReadReceipts(false, for: .direct(tablet.id))
    return (phone, tablet)
  }

  private func verifyMerge(
    _ manager: SessionManager, _ phone: Contact, _ tablet: Contact, of before: [ChatMessage]
  ) throws {
    XCTAssertEqual(manager.contacts.map(\.id), [Self.person])
    let bob = try XCTUnwrap(manager.knownContact(tablet.id))
    XCTAssertEqual(Set(bob.devices), [phone.id, tablet.id])
    XCTAssertEqual(bob.displayName, "Bobby")
    XCTAssertEqual(
      manager.unreadCount(.direct(bob.id)), 2, "the unread one and the one read after it")
    let after = manager.messages(with: bob)
    XCTAssertEqual(Set(after.map(\.id)), Set(before.map(\.id)))
    XCTAssertEqual(after.count, before.count)
    for message in before {
      let kept = after.first { $0.id == message.id }
      XCTAssertEqual(kept?.delivery, message.delivery)
      XCTAssertEqual(kept?.readAt, message.readAt)
      XCTAssertEqual(kept?.transport, message.transport)
    }
    let settings = manager.conversationSettings[.direct(bob.id)]
    XCTAssertNotNil(settings.mutedUntil)
    XCTAssertTrue(settings.readReceiptsOff)
    XCTAssertEqual(manager.conversationSettings.entries.count, 1)
  }

  func testTwoChatsOfOnePersonBecomeOne() async throws {
    let alice = try await makeFixture()
    let (phone, tablet) = try await twoContacts(alice)
    let before = alice.manager.messages(with: phone) + alice.manager.messages(with: tablet)
    alice.state.link([phone.id.hexEncoded, tablet.id.hexEncoded], as: Self.person.hexEncoded)
    alice.manager.absorbEngineEvents()
    try verifyMerge(alice.manager, phone, tablet, of: before)
    try verifyMerge(try await alice.relaunched(), phone, tablet, of: before)
  }

  /// The engine knows of a device before the app hears, so a crash leaves notes
  /// and settings under the old names.
  func testTwoChatsBecomeOneAfterACrash() async throws {
    for moved in [nil, \.phone, \.tablet] as [KeyPath<(phone: Contact, tablet: Contact), Contact>?]
    {
      let alice = try await makeFixture()
      let contacts = try await twoContacts(alice)
      let (phone, tablet) = contacts
      let before = alice.manager.messages(with: phone) + alice.manager.messages(with: tablet)
      if let moved {
        alice.state.link([contacts[keyPath: moved].id.hexEncoded], as: Self.person.hexEncoded)
        alice.manager.absorbEngineEvents()
      } else {
        XCTAssertTrue(alice.manager.persist())
      }
      alice.state.link([phone.id.hexEncoded, tablet.id.hexEncoded], as: Self.person.hexEncoded)
      let after = try await alice.relaunched()
      try verifyMerge(after, phone, tablet, of: before)
      try verifyMerge(try await alice.relaunched(), phone, tablet, of: before)
    }
  }

  /// Another device of the user's can learn that two devices are one person's
  /// and sync it, before this phone's client says so.
  func testAChatThatOnlyHistoryMovedStaysWithItsContact() async throws {
    let alice = try await makeFixture()
    let bob = try await addPeer("Bob", to: alice)
    alice.manager.send("hello", to: bob)
    await alice.bus.settle()
    let before = alice.manager.messages(with: bob)
    alice.state.history.link(bob.id.hexEncoded, to: Self.person.hexEncoded)

    let after = try await alice.relaunched()
    XCTAssertEqual(after.contacts.map(\.id), [bob.id])
    XCTAssertEqual(after.messages(with: bob).map(\.id), before.map(\.id))
    XCTAssertEqual(after.messages(with: bob).map(\.delivery), before.map(\.delivery))
    XCTAssertTrue(after.restoredChats.isEmpty)
    XCTAssertEqual(after.unreadCount(.direct(bob.id)), 0)
  }

  func testNoUnreadMessageTurnsReadWhenTwoChatsBecomeOne() {
    typealias Chat = ConversationSettings.Chat
    let (early, late) = (Date(timeIntervalSince1970: 1), Date(timeIntervalSince1970: 2))
    func chat(_ read: Date?, unread: Date?) -> Chat {
      Chat(settings: ConversationSettings(lastReadAt: read), hasMessages: true, firstUnread: unread)
    }
    for (old, new, expected) in [
      (chat(nil, unread: early), chat(late, unread: nil), early.previous),
      (chat(late, unread: nil), chat(nil, unread: early), early.previous),
      (chat(early, unread: nil), chat(late, unread: nil), late),
      (chat(nil, unread: late), chat(nil, unread: early), early.previous),
      (chat(nil, unread: nil), chat(nil, unread: nil), nil),
    ] {
      XCTAssertEqual(ConversationSettings.merged(moving: old, into: new).lastReadAt, expected)
    }
    let unused = Chat(settings: nil, hasMessages: false, firstUnread: nil)
    let archived = Chat(
      settings: ConversationSettings(archived: true), hasMessages: true, firstUnread: nil)
    XCTAssertTrue(ConversationSettings.merged(moving: unused, into: archived).archived)
    XCTAssertTrue(ConversationSettings.merged(moving: archived, into: unused).archived)
    let other = Chat(
      settings: ConversationSettings(pinned: true), hasMessages: true, firstUnread: nil)
    XCTAssertFalse(ConversationSettings.merged(moving: archived, into: other).archived)
  }

  func linkTablet(of bob: Contact, on phone: Fixture) {
    let state = phone.state
    let tablet = Self.tablet.hexEncoded
    var second = state.contacts[bob.id.hexEncoded]!
    second.memberId = tablet
    second.name = "Bob's tablet"
    second.trust = .unverified
    state.contacts[tablet] = second
    state.link([bob.id.hexEncoded, tablet], as: Self.person.hexEncoded)
  }

  func message(
    _ text: String, from device: Data, in chat: Data = person, id: String = UUID().uuidString
  ) -> EventBody {
    .message(
      from: ContactRef(
        memberId: device.hexEncoded, name: "Bob", conversationId: chat.hexEncoded),
      messageId: id, text: text, request: false, sentAtMs: 0, replyQuote: nil, linkPreview: nil,
      attachments: [])
  }

  func testAChatKeepsEverythingWhenTheContactLinksASecondDevice() async throws {
    let alice = try await makeFixture()
    let bob = try await addPeer("Bob", to: alice)
    let manager = alice.manager
    manager.send("before", to: bob)
    await alice.bus.settle()
    manager.renameContact(bob, to: "Bobby")
    manager.mute(.direct(bob.id), for: .always)
    manager.setPinned(true, .direct(bob.id))
    manager.setArchived(true, .direct(bob.id))
    manager.setReadReceipts(false, for: .direct(bob.id))
    manager.pendingSharedDraft = SharedDraft(chatID: bob.id, text: "a link")
    manager.openConversation(.direct(bob.id))
    let settings = manager.conversationSettings[.direct(bob.id)]
    let before = manager.messages(with: bob)

    linkTablet(of: bob, on: alice)
    manager.absorbEngineEvents()

    let moved = try XCTUnwrap(manager.knownContact(bob.id))
    XCTAssertEqual(manager.contacts.count, 1)
    XCTAssertEqual(moved.id, Self.person)
    XCTAssertEqual(moved.devices, [bob.id, Self.tablet])
    XCTAssertEqual(moved.firstDevice, bob.id)
    XCTAssertEqual(moved.displayName, "Bobby")
    XCTAssertEqual(manager.messages(with: moved), before)
    XCTAssertEqual(manager.conversationSettings[.direct(moved.id)], settings)
    XCTAssertNil(manager.conversationSettings.entries[.direct(bob.id)])
    XCTAssertEqual(manager.presenter.activeConversation, .direct(moved.id))
    XCTAssertEqual(manager.takeSharedDraft(for: moved.id), "a link")
    XCTAssertEqual(manager.chatContacts.map(\.id), [moved.id])
    XCTAssertEqual(manager.groupMemberName(Self.tablet), "Bobby")

    let after = try await alice.relaunched()
    let reopened = try XCTUnwrap(after.knownContact(Self.tablet))
    XCTAssertEqual(reopened, moved)
    XCTAssertEqual(after.messages(with: reopened).map(\.text), before.map(\.text))
    XCTAssertEqual(after.messages(with: reopened).map(\.delivery), before.map(\.delivery))
    XCTAssertEqual(after.conversationSettings[.direct(reopened.id)], settings)
  }

  func testASecondDeviceIsNotVerifiedUntilTheUserComparesItsNumber() async throws {
    let alice = try await makeFixture()
    let bob = try await addPeer("Bob", to: alice)
    XCTAssertTrue(alice.manager.isVerifiedInPerson(bob))
    linkTablet(of: bob, on: alice)
    alice.manager.absorbEngineEvents()
    XCTAssertFalse(alice.manager.isVerifiedInPerson(bob))

    let numbers = alice.manager.safetyNumbers(with: bobNow(alice))
    XCTAssertEqual(numbers.map(\.device), [bob.id, Self.tablet])
    XCTAssertEqual(numbers.map(\.state), [.verified, .unverified])
    XCTAssertEqual(numbers[0].number, alice.manager.safetyNumber(with: bob))
    XCTAssertEqual(Set(numbers.map(\.number.count)).count, 1)
    XCTAssertNotEqual(numbers[0].number, numbers[1].number)
    alice.manager.markVerifiedInPerson(bobNow(alice), device: Self.tablet)
    XCTAssertTrue(alice.manager.isVerifiedInPerson(bob))
    XCTAssertTrue(alice.manager.knownContact(bob.id)?.verifiedInPerson == true)
  }

  func testMessagesOfEachDeviceStandInOneChatAndEitherCanChangeThem() async throws {
    let alice = try await makeFixture()
    let bob = try await addPeer("Bob", to: alice)
    linkTablet(of: bob, on: alice)
    alice.state.emit(message("from the phone", from: bob.id))
    alice.state.emit(message("from the tablet", from: Self.tablet, id: "short-id"))
    alice.manager.absorbEngineEvents()
    XCTAssertEqual(
      alice.manager.messages(with: bobNow(alice)).suffix(2).map(\.text),
      ["from the phone", "from the tablet"])

    alice.state.emit(.reaction(
      from: ContactRef(
        memberId: bob.id.hexEncoded, name: "Bob", conversationId: Self.person.hexEncoded),
      messageId: "short-id", reaction: "👍"))
    alice.manager.absorbEngineEvents()
    XCTAssertEqual(alice.manager.messages(with: bobNow(alice)).last?.otherReactions, ["👍"])

    let before = alice.manager.messages(with: bobNow(alice)).map(\.text)
    let after = try await alice.relaunched()
    XCTAssertEqual(
      after.messages(with: try XCTUnwrap(after.knownContact(bob.id))).map(\.text), before)
  }

  func testSomeoneWithTwoDevicesCanBePutInAGroup() async throws {
    let alice = try await makeFixture()
    let bob = try await addPeer("Bob", to: alice)
    linkTablet(of: bob, on: alice)
    alice.manager.absorbEngineEvents()
    try await alice.manager.createGroup(
      name: "Birds", memberIDs: [Self.person],
      relayURL: try XCTUnwrap(URL(string: "https://relay.example")))
    let group = try XCTUnwrap(alice.manager.groups.first)
    XCTAssertTrue(group.members.contains { bobNow(alice).devices.contains($0) })
    XCTAssertThrowsError(
      try alice.manager.changeGroup(group, .add(Data(repeating: 1, count: 32))))
  }

  func testBlockingSomeoneBlocksEveryDevice() async throws {
    let alice = try await makeFixture()
    let bob = try await addPeer("Bob", to: alice)
    linkTablet(of: bob, on: alice)
    alice.manager.absorbEngineEvents()
    alice.manager.blockContact(bobNow(alice))
    XCTAssertTrue(alice.manager.isBlocked(memberID: bob.id))
    XCTAssertTrue(alice.manager.isBlocked(memberID: Self.tablet))
    XCTAssertTrue(alice.state.contacts.isEmpty)
    XCTAssertEqual(alice.state.blocked.map(\.conversationId), [Self.person.hexEncoded])

    let after = try await alice.relaunched()
    XCTAssertTrue(after.isBlocked(memberID: Self.tablet))
    XCTAssertEqual(alice.state.blocked.count, 1)
    after.unblockContact(id: Self.tablet)
    XCTAssertFalse(after.isBlocked(memberID: Self.tablet))
    XCTAssertTrue(alice.state.blocked.isEmpty)
  }

  func testAttachmentsChangedUnderTheOldNameReachTheMovedChat() async throws {
    let alice = try await makeFixture()
    let bob = try await addPeer("Bob", to: alice)
    alice.manager.send("slow", to: bob)
    let sent = try XCTUnwrap(alice.manager.messages(with: bob).last)
    linkTablet(of: bob, on: alice)
    alice.manager.absorbEngineEvents()
    alice.manager.editAttachments(at: .direct(contactID: bob.id, messageID: sent.id)) { list in
      list = [
        MessageAttachment(received: Attachment(
          mediaType: "image/jpeg", fileName: "a.jpg", size: 1, width: 1, height: 1,
          durationMs: 0, thumbnail: Data(), pointer: Data([1])))
      ]
    }
    XCTAssertEqual(alice.manager.messages(with: bobNow(alice)).last?.attachments.count, 1)
  }

  func bobNow(_ fixture: Fixture) -> Contact {
    fixture.manager.contacts.first { $0.id == Self.person }!
  }
}
