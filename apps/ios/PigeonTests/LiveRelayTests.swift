import CryptoKit
import Foundation
import PigeonClientSDK
import XCTest

@testable import Pigeon

/// Drives real `SessionManager`s with their real engines against a running
/// pigeon-relay. Skipped unless `PIGEON_LIVE_RELAY_URL` names one;
/// `scripts/live-relay-test.sh` starts a relay behind TLS and sets it.
@MainActor
final class LiveRelayTests: XCTestCase {
  var relayURL: URL!
  private var savedRelayURLs: [String]?
  private var savedDisabledRelays: [String]?
  private var savedDroppedRelays: Data?
  private var stores: [EncryptedStore] = []
  private var sessions: [SessionManager] = []

  override func setUp() async throws {
    guard let value = ProcessInfo.processInfo.environment["PIGEON_LIVE_RELAY_URL"],
      let url = URL(string: value)
    else {
      throw XCTSkip("PIGEON_LIVE_RELAY_URL is not set. Run scripts/live-relay-test.sh.")
    }
    relayURL = url
    savedRelayURLs = UserDefaults.standard.stringArray(forKey: "pigeon.relay.urls")
    savedDisabledRelays = UserDefaults.standard.stringArray(forKey: "pigeon.relay.disabled")
    savedDroppedRelays = UserDefaults.standard.data(forKey: "pigeon.relay.dropped")
    UserDefaults.standard.removeObject(forKey: "pigeon.relay.dropped")
    RelaySettings.setEntries([
      RelayEntry(url: url, enabled: true),
      RelayEntry(url: RelaySettings.recommendedURL, enabled: false),
    ])
  }

  override func tearDown() async throws {
    for session in sessions { session.releaseEngine() }
    sessions = []
    stores.forEach(wipeStoreFamily)
    stores = []
    guard relayURL != nil else { return }
    UserDefaults.standard.set(savedRelayURLs, forKey: "pigeon.relay.urls")
    UserDefaults.standard.set(savedDisabledRelays, forKey: "pigeon.relay.disabled")
    UserDefaults.standard.set(savedDroppedRelays, forKey: "pigeon.relay.dropped")
  }

  /// Bob drops the relay Alice's message waits on. He keeps reading it until
  /// Alice acknowledges his move, then stops.
  func testAMessageLeftOnADroppedRelayIsReadAfterTheMove() async throws {
    let secondRelay = try secondRelayURL()
    let a = try await launch("Alice")
    let b = try await launch("Bob")
    try await waitUntil("both mailboxes authenticated") {
      a.relayLinkState == .online && b.relayLinkState == .online
    }
    try await pair(requester: b, accepter: a)

    await setOnline(false, b)
    a.send("left on the old relay", to: try XCTUnwrap(a.contacts.first { $0.id == b.myMemberID }))
    try await waitUntil("the old relay stores Alice's message") {
      self.sent(a, to: b).last?.delivery == .sent
    }
    b.setRelayEntries([
      RelayEntry(url: secondRelay, enabled: true),
      RelayEntry(url: RelaySettings.recommendedURL, enabled: false),
    ])

    try await waitUntil("Bob reads the message on the relay he dropped") {
      self.texts(b, from: a).contains("left on the old relay")
    }
    try await waitUntil("Bob stops reading the dropped relay once Alice has his new card") {
      b.refreshConnections()
      return !b.relayStatuses.contains { $0.url == self.relayURL.absoluteString }
    }
    XCTAssertEqual(
      a.contacts.first { $0.id == b.myMemberID }?.relayURLs, [secondRelay],
      "Alice delivers to Bob's new relay")
  }

  /// Bob's card lists a relay that is down first. Alice's first contact and
  /// her messages still reach him through the relay that is up.
  func testACardWhoseFirstRelayIsDownIsReachedThroughItsSecond() async throws {
    let down = try XCTUnwrap(URL(string: "wss://localhost:1/ws"))
    let a = try await launch("Alice")
    RelaySettings.setEntries([
      RelayEntry(url: down, enabled: true),
      RelayEntry(url: relayURL, enabled: true),
      RelayEntry(url: RelaySettings.recommendedURL, enabled: false),
    ])
    let b = try await launch("Bob")
    XCTAssertEqual(b.myCard?.relayURLs, [down, relayURL])
    try await waitUntil("both mailboxes authenticated") {
      a.relayLinkState == .online && b.relayLinkState == .online
    }

    try await pair(requester: a, accepter: b)

    let bobOnAlice = try XCTUnwrap(a.contacts.first { $0.id == b.myMemberID })
    a.send("past the relay that is down", to: bobOnAlice)
    try await waitUntil("Bob receives Alice's message") {
      self.texts(b, from: a).contains("past the relay that is down")
    }
  }

  func testPairChatAndGroupOverTheRelay() async throws {
    let a = try await launch("Alice")
    let b = try await launch("Bob")
    try await waitUntil("both mailboxes authenticated") {
      a.relayLinkState == .online && b.relayLinkState == .online
    }
    try await pair(requester: b, accepter: a)

    let aliceOnBob = try XCTUnwrap(b.contacts.first { $0.id == a.myMemberID })
    b.send("hello from Bob over the relay", to: aliceOnBob)
    try await waitUntil("Alice receives Bob's message") {
      self.texts(a, from: b).contains("hello from Bob over the relay")
    }
    let bobOnAlice = try XCTUnwrap(a.contacts.first { $0.id == b.myMemberID })
    a.send("hello back from Alice", to: bobOnAlice)
    try await waitUntil("Bob receives Alice's reply") {
      self.texts(b, from: a).contains("hello back from Alice")
    }

    try await a.createGroup(
      name: "Birds", memberIDs: [try XCTUnwrap(b.myMemberID)], relayURL: relayURL)
    try await waitUntil("Bob joins the group") {
      b.groups.first?.members.contains(b.myID) == true
    }
    let group = try XCTUnwrap(a.groups.first)
    try a.sendGroupMessage("probe", in: group, replyToMessageID: nil, linkPreview: nil)
    try await waitUntil("Bob receives a group message") {
      self.groupTexts(b, group.groupID).contains("probe")
    }
    try await waitUntil("Alice's history has it once the relay returned it") {
      a.groupConversations[group.groupID]?.messages.last { $0.mine && $0.isMessage }?.isHeld == true
    }
    let probe = try XCTUnwrap(
      b.groupConversations[group.groupID]?.messages.last(where: \.isMessage))
    try b.toggleGroupReaction("🎉", to: probe, in: group.groupID)
    try await waitUntil("Bob's own reaction comes back into his history") {
      let entry = b.groupConversations[group.groupID]?.messages.last(where: \.isMessage)
      return entry?.unechoedReaction == nil && entry?.reactions[b.myID] == "🎉"
    }

    await setOnline(false, b)
    a.send("while Bob is away", to: try XCTUnwrap(a.contacts.first { $0.id == b.myMemberID }))
    try await Task.sleep(for: .seconds(2))
    XCTAssertFalse(texts(b, from: a).contains("while Bob is away"))
    await setOnline(true, b)
    try await waitUntil("Bob collects the message the relay held") {
      self.texts(b, from: a).contains("while Bob is away")
    }
  }

  func testPublicInviteJoinOverTheRelay() async throws {
    let a = try await launch("Alice")
    let c = try await launch("Carol")
    try await waitUntil("both mailboxes authenticated") {
      a.relayLinkState == .online && c.relayLinkState == .online
    }
    let group = try await openGroup(on: a)
    let link = try publicInvite(for: group, on: a)

    try await join(c, through: link, group: group)

    let carolGroup = try XCTUnwrap(c.groups.first { $0.groupID == group.groupID })
    try c.sendGroupMessage(
      "hello from Carol", in: carolGroup, replyToMessageID: nil, linkPreview: nil)
    try await waitUntil("Alice receives Carol's group message") {
      self.groupTexts(a, group.groupID).contains("hello from Carol")
    }
    let aliceGroup = try XCTUnwrap(a.groups.first { $0.groupID == group.groupID })
    try a.sendGroupMessage(
      "welcome, Carol", in: aliceGroup, replyToMessageID: nil, linkPreview: nil)
    try await waitUntil("Carol receives Alice's group message") {
      self.groupTexts(c, group.groupID).contains("welcome, Carol")
    }
  }

  /// Thirteen members: the Welcome (about 268 KB) is larger than the 256 KiB a
  /// relay mailbox entry holds, so only the Welcome drop can carry it. The
  /// members are contacts: a relay admits only 12 invite deposits a minute
  /// from one address, and every session here shares one.
  func testAGroupWhoseWelcomeOutgrowsAMailboxEntryFormsOverTheRelay() async throws {
    let a = try await launch("Alice")
    var members: [SessionManager] = []
    for index in 1...12 {
      let member = try await launch("Member \(index)")
      try await waitUntil("member \(index)'s mailbox authenticated") {
        a.relayLinkState == .online && member.relayLinkState == .online
      }
      try await pair(requester: member, accepter: a)
      members.append(member)
    }

    try await a.createGroup(
      name: "Flock", memberIDs: Set(try members.map { try XCTUnwrap($0.myMemberID) }),
      relayURL: relayURL)
    try await waitUntil("every member's join material arrives and the group forms") {
      a.groups.first?.members.count == 13
    }
    let group = try XCTUnwrap(a.groups.first)
    for member in members {
      try await waitUntil("each member fetches the Welcome drop and joins") {
        member.groups.first?.members.contains(member.myID) == true
      }
    }
    let last = try XCTUnwrap(members.last)
    let lastGroup = try XCTUnwrap(last.groups.first)
    try last.sendGroupMessage(
      "the thirteenth member", in: lastGroup, replyToMessageID: nil, linkPreview: nil)
    try await waitUntil("Alice receives the last member's group message") {
      self.groupTexts(a, group.groupID).contains("the thirteenth member")
    }
  }

  /// Alice (the owner) renames the group while Bob (an admin) promotes
  /// Carol, both on one epoch. The relay orders one first; the other admin's
  /// receipt skips it, and that admin takes the first commit from the log
  /// instead of resubmitting.
  func testTwoAdminsCommittingAtOnceEndOnTheCommitOrderedFirst() async throws {
    let a = try await launch("Alice")
    let b = try await launch("Bob")
    let c = try await launch("Carol")
    try await waitUntil("every mailbox authenticated") {
      [a, b, c].allSatisfy { $0.relayLinkState == .online }
    }
    try await pair(requester: b, accepter: a)
    try await pair(requester: c, accepter: a)
    try await a.createGroup(
      name: "Birds", memberIDs: [try XCTUnwrap(b.myMemberID), try XCTUnwrap(c.myMemberID)],
      relayURL: relayURL)
    try await waitUntil("Bob and Carol join the group") {
      [b, c].allSatisfy { $0.groups.first?.members.contains($0.myID) == true }
    }
    try a.changeGroup(try XCTUnwrap(a.groups.first), .promote(b.myID))
    try await waitUntil("Bob sees his promotion") {
      b.groups.first?.admins.contains(b.myID) == true
    }

    try a.changeGroup(try XCTUnwrap(a.groups.first), .rename("Swifts"))
    try b.changeGroup(try XCTUnwrap(b.groups.first), .promote(c.myID))

    try await waitUntil("both admins end on the commit ordered first") {
      guard let first = a.groups.first, let second = b.groups.first else { return false }
      let renamed = first.name == "Swifts"
      let promoted = first.admins.contains(c.myID)
      return renamed != promoted && first.name == second.name
        && first.admins == second.admins
        && first.epoch == second.epoch
    }
  }

  /// The first signal may find no connection open and is then dropped, never
  /// stored, so Alice keeps typing until Bob sees it.
  func testTypingReachesAnOpenChatAndGroup() async throws {
    let a = try await launch("Alice")
    let b = try await launch("Bob")
    try await waitUntil("both mailboxes authenticated") {
      a.relayLinkState == .online && b.relayLinkState == .online
    }
    try await pair(requester: b, accepter: a)
    try await a.createGroup(
      name: "Birds", memberIDs: [try XCTUnwrap(b.myMemberID)], relayURL: relayURL)
    try await waitUntil("Bob joins the group") {
      b.groups.first?.members.contains(b.myID) == true
    }
    let group = try XCTUnwrap(a.groups.first)

    try await typeUntilSeen(from: a, in: .direct(b.myID), by: b, as: .direct(a.myID))
    try await typeUntilSeen(
      from: a, in: .group(group.groupID), by: b, as: .group(group.groupID))
  }

  private func typeUntilSeen(
    from sender: SessionManager, in conversation: ConversationID, by reader: SessionManager,
    as shown: ConversationID
  ) async throws {
    sender.openConversation(conversation)
    for _ in 0..<20 where reader.typers(in: shown) != [sender.myID] {
      sender.draftChanged("he", in: conversation)
      try await Task.sleep(for: .seconds(1))
      sender.stopTyping(in: conversation)
    }
    sender.draftChanged("hello", in: conversation)
    try await waitUntil("Bob sees Alice typing") { reader.typers(in: shown) == [sender.myID] }
    sender.stopTyping(in: conversation)
    try await waitUntil("Bob sees Alice stop") { reader.typers(in: shown).isEmpty }
  }
}

extension LiveRelayTests {
  func secondRelayURL() throws -> URL {
    guard let value = ProcessInfo.processInfo.environment["PIGEON_LIVE_SECOND_RELAY_URL"],
      let url = URL(string: value)
    else {
      throw XCTSkip("PIGEON_LIVE_SECOND_RELAY_URL is not set. Run scripts/live-relay-test.sh.")
    }
    return url
  }

  private func openGroup(on admin: SessionManager) async throws -> ChatGroup {
    try await admin.createGroup(name: "Open birds", memberIDs: [], relayURL: relayURL)
    let group = try XCTUnwrap(admin.groups.first)
    try await waitUntil("the group registers with the relay") {
      admin.pendingGroupRegistrationIDs.isEmpty
    }
    return group
  }

  private func publicInvite(
    for group: ChatGroup, on admin: SessionManager
  ) throws -> GroupInviteLink {
    let invite = try admin.createGroupInvite(
      groupID: group.groupID, publicMode: true, expiresAt: .now + 3_600)
    return try XCTUnwrap(GroupInviteLink(scanned: try XCTUnwrap(invite.shareURL?.absoluteString)))
  }

  private func join(
    _ joiner: SessionManager, through link: GroupInviteLink, group: ChatGroup
  ) async throws {
    try joiner.requestGroupInviteJoin(link)
    try await waitUntil("the joiner fetches its Welcome drop and joins") {
      joiner.groups.contains {
        $0.groupID == group.groupID && $0.members.contains(joiner.myID)
      }
    }
  }

  func launch(_ name: String) async throws -> SessionManager { try await launch(name) { _ in } }

  func launch(
    _ name: String, prepare: (SessionManager) -> Void
  ) async throws -> SessionManager {
    let seed = randomSeed()
    let manager = liveSession(
      identity: try IdentityManager(store: InMemoryKeyStore(seed: seed)), scopedKeySeed: seed)
    let store = EncryptedStore(
      key: SymmetricKey(size: .bits256), fileName: "live-\(name)-\(UUID().uuidString).store")
    stores.append(store)
    prepare(manager)
    try await manager.attachStore(store)
    manager.setMyName(name)
    manager.setAppActive(true)
    return manager
  }

  func liveSession(identity: IdentityManager, scopedKeySeed: Data) -> SessionManager {
    let manager = SessionManager(identity: identity, background: nil) { session, store in
      let provider = session.makeCoreIdentityProvider(session.identity)
      session.coreIdentityProvider = provider
      return try await EngineLauncher(
        session: session, store: store, identity: provider
      ).open()
    }
    manager.useSeededScopedKeys(scopedKeySeed)
    sessions.append(manager)
    return manager
  }

  /// Takes one session on or off its relays. The setting is shared by every
  /// session in the test.
  func setOnline(_ isOnline: Bool, _ manager: SessionManager) async {
    manager.connections?.want(EngineConnections.Wanted(
      isOn: isOnline, relays: AppState.usable(manager.relayURLs)))
    await manager.connections?.settle()
  }

  func pair(requester: SessionManager, accepter: SessionManager) async throws {
    let link = try XCTUnwrap(accepter.myCard?.shareURL?.absoluteString)
    let card = try XCTUnwrap(ContactCard(scanned: link))
    XCTAssertTrue(requester.addContact(card, admission: .outgoingRequest))
    let outgoing = try XCTUnwrap(requester.contacts.first { $0.id == accepter.myMemberID })
    requester.send("first contact", to: outgoing)
    try await waitUntil("the accepter sees the message request") {
      accepter.contacts.contains { $0.id == requester.myMemberID && $0.requestState == .incoming }
        && self.texts(accepter, from: requester).contains("first contact")
    }
    accepter.acceptMessageRequest(
      from: try XCTUnwrap(accepter.contacts.first { $0.id == requester.myMemberID }))
    try await waitUntil("the requester sees the acceptance") {
      requester.contacts.contains { $0.id == accepter.myMemberID && $0.requestState == .none }
    }
  }

  /// `waitUntil` with its default timeout, for tests in other files.
  func eventually(_ what: String, _ condition: @escaping () -> Bool) async throws {
    try await waitUntil(what, condition)
  }

  func waitUntil(
    _ what: String, timeout: Duration = .seconds(60), _ condition: () -> Bool
  ) async throws {
    let deadline = ContinuousClock.now + timeout
    while !condition() {
      guard ContinuousClock.now < deadline else {
        XCTFail("timed out waiting until \(what)")
        throw CancellationError()
      }
      try await Task.sleep(for: .milliseconds(100))
    }
  }

  func sent(_ manager: SessionManager, to peer: SessionManager) -> [ChatMessage] {
    guard let contact = manager.contacts.first(where: { $0.id == peer.myMemberID }) else {
      return []
    }
    return manager.messages(with: contact).filter { $0.mine && !$0.system }
  }

  func texts(_ manager: SessionManager, from peer: SessionManager) -> [String] {
    guard let contact = manager.contacts.first(where: { $0.id == peer.myMemberID }) else {
      return []
    }
    return manager.messages(with: contact).filter { !$0.system }.map(\.text)
  }

  func groupTexts(_ manager: SessionManager, _ groupID: Data) -> [String] {
    (manager.groupConversations[groupID]?.messages ?? []).compactMap { message in
      if case .message(let text, _) = message.content { return text }
      return nil
    }
  }
}
