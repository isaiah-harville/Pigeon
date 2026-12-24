import PigeonClientSDK
import XCTest

@testable import Pigeon

/// What the devices of a contact, and the user's other devices, do to a chat.
extension SessionEngineTests {
  private static let iPad = Data(repeating: 0x1D, count: HistoryMessageRef.memberIDBytes)

  private func linkIPad(to alice: Fixture) {
    alice.state.linkedDevices = [
      LinkedDevice(
        device: alice.manager.memberID.hexEncoded, name: "Alice", linkedBy: nil,
        isThisDevice: true),
      LinkedDevice(
        device: Self.iPad.hexEncoded, name: "Alice's iPad",
        linkedBy: alice.manager.memberID.hexEncoded, isThisDevice: false),
    ]
    alice.manager.absorbEngineEvents()
  }

  private func did(_ action: OwnAction, in chat: Data, on alice: Fixture) {
    alice.state.emit(.person(event: .ownDevice(
      device: Self.iPad.hexEncoded, conversationId: chat.hexEncoded, action: action)))
    alice.manager.absorbEngineEvents()
  }

  private func text(_ text: String, id: String) -> OwnAction {
    .message(
      messageId: id, text: text, sentAtMs: 0, replyQuote: nil, linkPreview: nil, attachments: [])
  }

  func testAChatSaysWhenAContactAddsAndRemovesADevice() async throws {
    let alice = try await makeFixture()
    let bob = try await addPeer("Bob", to: alice)
    let id = UUID().uuidString
    func changed(added: [Data], removed: [Data]) -> EventBody {
      .person(event: .devicesChanged(
        account: DirectoryAccount(directory: "linked-devices.pigeon", account: "a"),
        conversationId: Self.person.hexEncoded, added: added.map(\.hexEncoded),
        removed: removed.map(\.hexEncoded), rejected: [], allReplaced: false,
        thisDeviceRemoved: false))
    }
    for _ in 0..<2 {
      alice.state.events.append(
        Event(id: id, body: changed(added: [bob.id, Self.tablet], removed: [])))
      linkTablet(of: bob, on: alice)
      alice.manager.absorbEngineEvents()
    }
    alice.state.emit(changed(added: [], removed: [Self.tablet]))
    alice.manager.absorbEngineEvents()
    let lines = [
      "Bob added a device, “Bob's tablet”. Compare its safety number to verify it.",
      "Bob removed a device.",
    ]
    XCTAssertEqual(alice.manager.messages(with: bobNow(alice)).map(\.text), lines)
    let after = try await alice.relaunched()
    XCTAssertEqual(after.conversationStore.messages(for: Self.person).map(\.text), lines)
    XCTAssertEqual(after.unreadCount(.direct(Self.person)), 0)
  }

  func testAChatShowsWhatTheUserDidOnAnotherDevice() async throws {
    let alice = try await makeFixture()
    let bob = try await addPeer("Bob", to: alice)
    linkIPad(to: alice)
    alice.state.emit(message("hi", from: bob.id, in: bob.id, id: "from-bob"))
    alice.manager.absorbEngineEvents()
    XCTAssertEqual(alice.manager.unreadCount(.direct(bob.id)), 1)

    let id = UUID().uuidString
    for _ in 0..<2 { did(text("from the iPad", id: id), in: bob.id, on: alice) }
    did(.reaction(messageId: "from-bob", reaction: "👍"), in: bob.id, on: alice)
    did(.read(messageIds: ["from-bob"]), in: bob.id, on: alice)
    let rows = alice.manager.messages(with: bob)
    XCTAssertEqual(rows.map(\.text), ["hi", "from the iPad"])
    XCTAssertEqual(rows.map(\.mine), [false, true])
    XCTAssertEqual(rows[0].personalReaction, "👍")
    XCTAssertEqual(rows[1].delivery, .sent)
    XCTAssertEqual(alice.manager.unreadCount(.direct(bob.id)), 0)

    did(.messageEdited(editId: "e", messageId: id, text: "changed"), in: bob.id, on: alice)
    XCTAssertEqual(alice.manager.messages(with: bob).last?.text, "changed")
    did(.messageEdited(editId: "e", messageId: "from-bob", text: "x"), in: bob.id, on: alice)
    XCTAssertEqual(alice.manager.messages(with: bob).first?.text, "hi")

    let row = try XCTUnwrap(alice.manager.messages(with: bob).last)
    XCTAssertFalse(alice.manager.canResend(row, to: bob))
    XCTAssertTrue(alice.manager.canDeleteForMe(row))
    alice.manager.expireStaleDeliveries(now: .distantFuture)
    XCTAssertEqual(alice.manager.messages(with: bob).last?.delivery, .sent)

    let after = try await alice.relaunched()
    XCTAssertEqual(after.messages(with: bob).map(\.text), ["hi", "changed"])
    alice.state.emit(.person(event: .ownDevice(
      device: Self.iPad.hexEncoded, conversationId: bob.id.hexEncoded,
      action: .messageDeleted(deletionId: "d", messageId: id))))
    after.absorbEngineEvents()
    XCTAssertEqual(after.messages(with: bob).last?.deletedForEveryone, true)
  }

  func testDecisionsOnAnotherDeviceApplyHere() async throws {
    let alice = try await makeFixture()
    let bob = try await addPeer("Bob", to: alice)
    linkIPad(to: alice)
    let known = try XCTUnwrap(alice.state.contacts[bob.id.hexEncoded])
    alice.manager.send("hello", to: bob)

    alice.state.contacts[bob.id.hexEncoded] = nil
    did(.blocked(name: "Bob"), in: bob.id, on: alice)
    XCTAssertTrue(alice.manager.isBlocked(memberID: bob.id))
    XCTAssertTrue(alice.manager.contacts.isEmpty)
    XCTAssertTrue(alice.manager.messages(with: bob).isEmpty)
    did(text("no", id: UUID().uuidString), in: bob.id, on: alice)
    XCTAssertTrue(alice.manager.messages(with: bob).isEmpty)

    did(.unblocked, in: bob.id, on: alice)
    XCTAssertFalse(alice.manager.isBlocked(memberID: bob.id))
    alice.state.contacts[bob.id.hexEncoded] = known
    did(.accepted(name: "Bob"), in: bob.id, on: alice)
    let again = try XCTUnwrap(alice.manager.contacts.first)
    XCTAssertEqual(again.id, bob.id)
    XCTAssertEqual(again.requestState, .none)
    XCTAssertFalse(again.verifiedInPerson, "another device's word verifies nobody here")
  }

  /// All of it waits when this phone was locked or offline.
  func testAChatAcceptedAndMadeEphemeralElsewhereStaysOffDisk() async throws {
    let alice = try await makeFixture()
    let bob = try await addPeer("Bob", to: alice)
    linkIPad(to: alice)
    let index = try XCTUnwrap(alice.manager.contactIndex(bob.id))
    alice.manager.contacts[index].requestState = .incoming
    for action: OwnAction in [
      .accepted(name: "Bob"), .ephemeralChanged(enabled: true),
      text("secret", id: UUID().uuidString),
    ] {
      alice.state.emit(.person(event: .ownDevice(
        device: Self.iPad.hexEncoded, conversationId: bob.id.hexEncoded, action: action)))
    }
    alice.manager.absorbEngineEvents()
    XCTAssertTrue(alice.manager.isEphemeral(bob))
    XCTAssertEqual(alice.manager.messages(with: bob).last?.text, "secret")
    XCTAssertFalse(alice.state.history.messages.contains { "\($0)".contains("secret") })
  }

  /// The other device names the person. Here the contact still has the name of
  /// their device, and history has to know both.
  func testAnEphemeralChatNamedByAPersonStaysOffDisk() async throws {
    let alice = try await makeFixture()
    let bob = try await addPeer("Bob", to: alice)
    linkIPad(to: alice)
    alice.state.persons[Self.person.hexEncoded] = FakePerson(devices: [
      bob.id.hexEncoded, Self.tablet.hexEncoded,
    ])
    for action: OwnAction in [
      .accepted(name: "Bob"), .ephemeralChanged(enabled: true),
      text("secret", id: UUID().uuidString),
    ] {
      did(action, in: Self.person, on: alice)
    }
    XCTAssertEqual(
      alice.manager.messages(with: bobNow(alice)).map(\.text), ["Ephemeral enabled", "secret"])
    XCTAssertFalse(alice.state.history.messages.contains { "\($0)".contains("secret") })
    let after = try await alice.relaunched()
    did(text("a second secret", id: UUID().uuidString), in: Self.person, on: alice)
    after.absorbEngineEvents()
    XCTAssertFalse(alice.state.history.messages.contains { "\($0)".contains("secret") })
  }

  /// Bob wrote from the phone before, and his tablet answers what the user
  /// wrote on the iPad.
  func testAChatNamedByAPersonGoesOnWithEveryDevice() async throws {
    let alice = try await makeFixture()
    let bob = try await addPeer("Bob", to: alice)
    linkIPad(to: alice)
    alice.state.emit(message("from the phone", from: bob.id, in: bob.id))
    alice.manager.absorbEngineEvents()
    alice.state.persons[Self.person.hexEncoded] = FakePerson(devices: [
      bob.id.hexEncoded, Self.tablet.hexEncoded,
    ])
    did(text("from the iPad", id: UUID().uuidString), in: Self.person, on: alice)
    var second = try XCTUnwrap(alice.state.contacts[bob.id.hexEncoded])
    (second.memberId, second.conversationId) = (Self.tablet.hexEncoded, Self.person.hexEncoded)
    alice.state.contacts[Self.tablet.hexEncoded] = second
    alice.state.emit(.person(event: .conversationRenamed(
      from: Self.tablet.hexEncoded, to: Self.person.hexEncoded)))
    alice.state.emit(message("from the tablet", from: Self.tablet))
    alice.manager.absorbEngineEvents()

    let lines = ["from the phone", "from the iPad", "from the tablet"]
    XCTAssertEqual(alice.manager.contacts.map(\.id), [Self.person])
    XCTAssertEqual(alice.manager.contacts.first?.requestState, ContactRequestState.none)
    XCTAssertEqual(alice.manager.messages(with: bobNow(alice)).map(\.text), lines)
    let after = try await alice.relaunched()
    XCTAssertEqual(after.conversationStore.messages(for: Self.person).map(\.text), lines)
    XCTAssertTrue(after.clearMessages(in: .direct(Self.person)))
    XCTAssertTrue(alice.state.history.messages.isEmpty)
  }

  /// Nobody compared the tablet, and it now reads what the user writes there.
  func testAVerifiedContactWithAnUncheckedDeviceIsNotVerified() async throws {
    let alice = try await makeFixture()
    let bob = try await addPeer("Bob", to: alice)
    linkIPad(to: alice)
    alice.state.contacts[bob.id.hexEncoded]?.trust = .verifiedInPerson
    alice.manager.contacts[0].verifiedInPerson = true
    alice.state.persons[Self.person.hexEncoded] = FakePerson(devices: [
      bob.id.hexEncoded, Self.tablet.hexEncoded,
    ])
    did(.accepted(name: "Bob"), in: Self.person, on: alice)
    XCTAssertEqual(alice.manager.contacts.map(\.id), [Self.person])
    XCTAssertEqual(alice.manager.contacts.first?.verifiedInPerson, false)
    let after = try await alice.relaunched()
    XCTAssertEqual(after.contacts.first?.verifiedInPerson, false)
  }

  func testAPersonBlockedElsewhereIsBlockedOnAllTheirDevices() async throws {
    let alice = try await makeFixture()
    let bob = try await addPeer("Bob", to: alice)
    linkIPad(to: alice)
    alice.state.persons[Self.person.hexEncoded] = FakePerson(devices: [
      bob.id.hexEncoded, Self.tablet.hexEncoded,
    ])
    for _ in 0..<2 { did(.blocked(name: "Bob"), in: Self.person, on: alice) }
    XCTAssertEqual(alice.manager.blockedContacts.map(\.id), [Self.person])
    XCTAssertTrue(alice.manager.isBlocked(memberID: Self.tablet))
    XCTAssertTrue(alice.manager.contacts.isEmpty)
  }

  /// The client makes the contact before it knows whose device it is.
  func testSomeoneWithTwoDevicesAcceptedElsewhereIsAContactHere() async throws {
    let alice = try await makeFixture()
    let bob = try await addPeer("Bob", to: alice)
    linkIPad(to: alice)
    alice.manager.contacts = []
    did(.accepted(name: "Bob"), in: Self.person, on: alice)
    XCTAssertEqual(alice.manager.contacts.map(\.id), [bob.id])
    linkTablet(of: bob, on: alice)
    alice.manager.absorbEngineEvents()
    XCTAssertEqual(alice.manager.contacts.map(\.id), [Self.person])
  }

  func testReadingElsewhereClearsAnUnreadMark() async throws {
    let alice = try await makeFixture()
    let bob = try await addPeer("Bob", to: alice)
    linkIPad(to: alice)
    alice.state.emit(message("hi", from: bob.id, in: bob.id, id: "from-bob"))
    alice.manager.absorbEngineEvents()
    alice.manager.markUnread(.direct(bob.id))
    did(.read(messageIds: ["from-bob"]), in: bob.id, on: alice)
    XCTAssertEqual(alice.manager.unreadCount(.direct(bob.id)), 0)
  }

  /// The user's other devices record what is sent again.
  func testAnEndedEphemeralMessageStaysUnsentOnceAnotherDeviceWouldKeepIt() async throws {
    let alice = try await makeFixture()
    let bob = try await addPeer("Bob", to: alice)
    alice.manager.setEphemeral(true, for: bob)
    alice.manager.send("secret", to: bob)
    alice.manager.setEphemeral(false, for: bob)
    let row = try XCTUnwrap(alice.manager.messages(with: bob).first { $0.text == "secret" })
    XCTAssertTrue(alice.manager.canResend(row, to: bob))
    linkIPad(to: alice)
    XCTAssertFalse(alice.manager.canResend(row, to: bob))
    alice.manager.transmit(row, to: bob)
    XCTAssertEqual(
      alice.manager.conversationStore.delivery(messageID: row.id, contactID: bob.id), .failed)
  }

  func testAnEphemeralChatStaysOffDiskWhenTheUserWritesElsewhere() async throws {
    let alice = try await makeFixture()
    let bob = try await addPeer("Bob", to: alice)
    linkIPad(to: alice)
    did(.ephemeralChanged(enabled: true), in: bob.id, on: alice)
    did(text("secret", id: UUID().uuidString), in: bob.id, on: alice)
    XCTAssertEqual(alice.manager.messages(with: bob).last?.text, "secret")
    let after = try await alice.relaunched()
    XCTAssertFalse(after.messages(with: bob).contains { $0.text == "secret" })
  }

  func testTheUsersDevicesKeepTheDayTheyWereFirstSeen() async throws {
    let alice = try await makeFixture()
    linkIPad(to: alice)
    let seen = alice.manager.ownDevices
    XCTAssertEqual(seen.map(\.name), ["Alice", "Alice's iPad"])
    XCTAssertEqual(alice.manager.groupMemberName(Self.iPad), "You")
    let after = try await alice.relaunched()
    XCTAssertEqual(after.ownDevices, seen)
    alice.state.linkedDevices.removeLast()
    after.absorbEngineEvents()
    XCTAssertEqual(after.otherOwnDevices, [])
    XCTAssertTrue(after.isMine(Self.iPad), "what it sent is still the user's")
  }

  func testAGroupMessageFromAnotherDeviceIsTheUsers() async throws {
    let alice = try await makeFixture()
    let bob = try await addPeer("Bob", to: alice)
    linkIPad(to: alice)
    try await alice.manager.createGroup(
      name: "Birds", memberIDs: [bob.id],
      relayURL: try XCTUnwrap(URL(string: "https://relay.example")))
    let group = try XCTUnwrap(alice.manager.groups.first)
    func send(_ text: String, from sender: Data, _ id: String) {
      alice.state.emit(.groupMessage(
        groupId: group.groupID.hexEncoded,
        from: MemberRef(memberId: sender.hexEncoded, personId: nil, isMe: false),
        messageId: String(repeating: id, count: 32), text: text, replyTo: nil, linkPreview: nil,
        attachments: []))
      alice.manager.absorbEngineEvents()
    }
    send("mine", from: Self.iPad, "a")
    XCTAssertEqual(alice.manager.unreadCount(.group(group.groupID)), 0)
    send("theirs", from: bob.id, "b")
    XCTAssertEqual(alice.manager.unreadCount(.group(group.groupID)), 1)
    alice.state.emit(.groupRead(
      groupId: group.groupID.hexEncoded,
      by: MemberRef(memberId: Self.iPad.hexEncoded, personId: nil, isMe: true),
      messageIds: [String(repeating: "b", count: 32)]))
    alice.manager.absorbEngineEvents()
    XCTAssertEqual(alice.manager.unreadCount(.group(group.groupID)), 0)

    alice.state.emit(.person(event: .groupDeviceChanged(
      groupId: group.groupID.hexEncoded, personId: Self.person.hexEncoded,
      device: Self.iPad.hexEncoded, change: .joined, by: bob.id.hexEncoded)))
    alice.manager.absorbEngineEvents()
    let last = try XCTUnwrap(alice.manager.groupConversations[group.groupID]?.messages.last)
    XCTAssertEqual(last.content, .status(.deviceChanged(device: Self.iPad, joined: true)))
  }
}
