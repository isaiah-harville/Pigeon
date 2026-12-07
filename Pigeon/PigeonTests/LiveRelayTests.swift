import CryptoKit
import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

/// Drives real `SessionManager`s with their real relay transports against a
/// running pigeon-relay. Skipped unless `PIGEON_LIVE_RELAY_URL` names one;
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
    // Every session shares one address, and a relay admits 32 sockets from
    // one address, so a finished test's sessions must let theirs go.
    for session in sessions {
      session.relay?.setEnabled(false)
      session.pairwiseRelay.disconnect()
      session.groupRelay.disconnect()
      session.groupInviteRelay.disconnect()
    }
    sessions = []
    stores.forEach(wipeStoreFamily)
    stores = []
    guard relayURL != nil else { return }
    PushRegistrationStore.standard.save(PushRegistrations())
    UserDefaults.standard.set(savedRelayURLs, forKey: "pigeon.relay.urls")
    UserDefaults.standard.set(savedDisabledRelays, forKey: "pigeon.relay.disabled")
    UserDefaults.standard.set(savedDroppedRelays, forKey: "pigeon.relay.dropped")
  }

  /// Bob drops the relay Alice's message waits on. He keeps reading it until
  /// Alice acknowledges his move, then stops.
  func testAMessageLeftOnADroppedRelayIsReadAfterTheMove() async throws {
    let secondRelay = try secondRelayURL()
    let a = try launch("Alice")
    let b = try launch("Bob")
    try await waitUntil("both mailboxes authenticated") {
      a.relay?.linkState == .online && b.relay?.linkState == .online
    }
    try await pair(requester: b, accepter: a)
    let bobRelay = try XCTUnwrap(b.relay)

    bobRelay.setEnabled(false)
    a.send("left on the old relay", to: try XCTUnwrap(a.contacts.first { $0.id == b.myMemberID }))
    try await waitUntil("the old relay stores Alice's message") {
      (try? a.coreClient?.stateSnapshot().pendingOutbound.isEmpty) == true
    }
    b.setRelayEntries([
      RelayEntry(url: secondRelay, enabled: true),
      RelayEntry(url: RelaySettings.recommendedURL, enabled: false),
    ])
    bobRelay.setEnabled(true)

    try await waitUntil("Bob reads the message on the relay he dropped") {
      self.texts(b, from: a).contains("left on the old relay")
    }
    try await waitUntil("Bob stops reading the dropped relay once Alice has his new card") {
      bobRelay.connections[self.relayURL]?.authenticate != true
    }
    XCTAssertEqual(
      a.contacts.first { $0.id == b.myMemberID }?.relayURLs, [secondRelay],
      "Alice delivers to Bob's new relay")
  }

  /// Bob's card lists a relay that is down first. Alice's first contact and
  /// her messages still reach him through the relay that is up.
  func testACardWhoseFirstRelayIsDownIsReachedThroughItsSecond() async throws {
    let down = try XCTUnwrap(URL(string: "wss://localhost:1/ws"))
    let a = try launch("Alice")
    RelaySettings.setEntries([
      RelayEntry(url: down, enabled: true),
      RelayEntry(url: relayURL, enabled: true),
      RelayEntry(url: RelaySettings.recommendedURL, enabled: false),
    ])
    let b = try launch("Bob")
    XCTAssertEqual(b.myCard?.relayURLs, [down, relayURL])
    try await waitUntil("both mailboxes authenticated") {
      a.relay?.linkState == .online && b.relay?.linkState == .online
    }

    try await pair(requester: a, accepter: b)

    let bobOnAlice = try XCTUnwrap(a.contacts.first { $0.id == b.myMemberID })
    a.send("past the relay that is down", to: bobOnAlice)
    try await waitUntil("Bob receives Alice's message") {
      self.texts(b, from: a).contains("past the relay that is down")
    }
  }

  func testPairChatAndGroupOverTheRelay() async throws {
    let a = try launch("Alice")
    let b = try launch("Bob")
    try await waitUntil("both mailboxes authenticated") {
      a.relay?.linkState == .online && b.relay?.linkState == .online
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
      b.groups.first?.memberIdentities.contains(b.myID) == true
    }
    let group = try XCTUnwrap(a.groups.first)
    try a.sendGroupMessage("probe", in: group, replyToMessageID: nil, linkPreview: nil)
    try await waitUntil("Bob receives a group message") {
      self.groupTexts(b, group.groupID).contains("probe")
    }

    b.relay?.setEnabled(false)
    a.send("while Bob is away", to: try XCTUnwrap(a.contacts.first { $0.id == b.myMemberID }))
    try await Task.sleep(for: .seconds(2))
    XCTAssertFalse(texts(b, from: a).contains("while Bob is away"))
    b.relay?.setEnabled(true)
    try await waitUntil("Bob collects the message the relay held") {
      self.texts(b, from: a).contains("while Bob is away")
    }
  }

  func testAPushOptOutMadeWhileTheRelayIsUnreachableReachesItOnReconnect() async throws {
    let a = try launch("Alice")
    let relay = try XCTUnwrap(a.relay)
    try await waitUntil("the mailbox authenticates") { relay.linkState == .online }
    relay.setPushToken(String(repeating: "a1", count: 32))

    relay.setEnabled(false)
    relay.setPushToken(nil)
    XCTAssertEqual(
      PushRegistrationStore.standard.load().removals(pendingAt: relayURL),
      [String(repeating: "a1", count: 32)])

    relay.setEnabled(true)
    try await waitUntil("the relay confirms the removal") {
      PushRegistrationStore.standard.load().pendingRemovals.isEmpty
    }
  }

  func testPublicInviteJoinOverTheRelay() async throws {
    let a = try launch("Alice")
    let c = try launch("Carol")
    try await waitUntil("both mailboxes authenticated") {
      a.relay?.linkState == .online && c.relay?.linkState == .online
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
    let a = try launch("Alice")
    var members: [SessionManager] = []
    for index in 1...12 {
      let member = try launch("Member \(index)")
      try await waitUntil("member \(index)'s mailbox authenticated") {
        a.relay?.linkState == .online && member.relay?.linkState == .online
      }
      try await pair(requester: member, accepter: a)
      members.append(member)
    }

    try await a.createGroup(
      name: "Flock", memberIDs: Set(try members.map { try XCTUnwrap($0.myMemberID) }),
      relayURL: relayURL)
    try await waitUntil("every member's join material arrives and the group forms") {
      a.groups.first?.memberIdentities.count == 13
    }
    let group = try XCTUnwrap(a.groups.first)
    for member in members {
      try await waitUntil("each member fetches the Welcome drop and joins") {
        member.groups.first?.memberIdentities.contains(member.myID) == true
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
    let a = try launch("Alice")
    let b = try launch("Bob")
    let c = try launch("Carol")
    try await waitUntil("every mailbox authenticated") {
      [a, b, c].allSatisfy { $0.relay?.linkState == .online }
    }
    try await pair(requester: b, accepter: a)
    try await pair(requester: c, accepter: a)
    try await a.createGroup(
      name: "Birds", memberIDs: [try XCTUnwrap(b.myMemberID), try XCTUnwrap(c.myMemberID)],
      relayURL: relayURL)
    try await waitUntil("Bob and Carol join the group") {
      [b, c].allSatisfy { $0.groups.first?.memberIdentities.contains($0.myID) == true }
    }
    try a.changeGroupPolicy(
      .adminPromoted, in: try XCTUnwrap(a.groups.first), subjectIdentity: b.myID,
      stringValue: "", boolValue: false)
    try await waitUntil("Bob sees his promotion") {
      b.groups.first?.adminIdentities.contains(b.myID) == true
    }

    try a.changeGroupPolicy(
      .nameChanged, in: try XCTUnwrap(a.groups.first), subjectIdentity: Data(),
      stringValue: "Swifts", boolValue: false)
    try b.changeGroupPolicy(
      .adminPromoted, in: try XCTUnwrap(b.groups.first), subjectIdentity: c.myID,
      stringValue: "", boolValue: false)

    try await waitUntil("both admins end on the commit ordered first") {
      guard let first = a.groups.first, let second = b.groups.first else { return false }
      let renamed = first.name == "Swifts"
      let promoted = first.adminIdentities.contains(c.myID)
      return renamed != promoted && first.name == second.name
        && first.adminIdentities == second.adminIdentities
        && first.coordinatorSequence == second.coordinatorSequence
        && first.epoch == second.epoch
    }
  }

  /// Typing goes as a live publish on Alice's own unauthenticated connection,
  /// never her mailbox subscription on the relay they share. The first finds
  /// none open, is dropped, and opens one; a later one goes out on it. Bob's
  /// subscription gets it once, the relay keeps no copy to deliver again, and
  /// Alice's core takes each as delivered.
  func testDirectTypingReachesAnOpenMailboxAndIsNeverStored() async throws {
    let a = try launch("Alice")
    let b = try launch("Bob")
    try await waitUntil("both mailboxes authenticated") {
      a.relay?.linkState == .online && b.relay?.linkState == .online
    }
    try await pair(requester: b, accepter: a)
    try await waitUntil("both outbound queues drain") {
      self.pendingOutbound(a).isEmpty && self.pendingOutbound(b).isEmpty
    }
    try await Task.sleep(for: .seconds(1))
    let bobRelay = try XCTUnwrap(b.relay)
    let consume = bobRelay.onMessage
    var arrivals = 0
    bobRelay.onMessage = { message, peer in
      arrivals += 1
      return consume?(message, peer) ?? .retryAfterRestart
    }

    let bob = try XCTUnwrap(a.contacts.first { $0.id == b.myMemberID })
    try a.sendDirectCoreApplication(.typing(isTyping: true), id: UUID(), to: bob)
    try await Task.sleep(for: .seconds(1))
    XCTAssertEqual(arrivals, 0, "the first typing signal found no connection of Alice's open")
    for _ in 0..<20 where arrivals == 0 {
      try a.sendDirectCoreApplication(.typing(isTyping: true), id: UUID(), to: bob)
      try await Task.sleep(for: .seconds(1))
    }
    XCTAssertEqual(arrivals, 1, "Bob's open mailbox gets the live publish")
    let aliceOnBob = try XCTUnwrap(a.myMemberID)
    try await waitUntil("Bob's core applies it and Bob sees Alice typing") {
      b.typers(in: .direct(aliceOnBob)) == [aliceOnBob]
    }
    XCTAssertFalse(pendingOutbound(a).contains { $0.delivery == .live })

    bobRelay.resubscribeOwnRelays()
    try await Task.sleep(for: .seconds(3))
    XCTAssertEqual(arrivals, 1, "the relay delivered the live publish again")
  }

  /// Group typing goes as a `signal` to the group's other open connections,
  /// and Alice's core takes it as delivered.
  func testGroupTypingReachesAnOpenMemberAsASignal() async throws {
    let a = try launch("Alice")
    let b = try launch("Bob")
    try await waitUntil("both mailboxes authenticated") {
      a.relay?.linkState == .online && b.relay?.linkState == .online
    }
    try await pair(requester: b, accepter: a)
    try await a.createGroup(
      name: "Birds", memberIDs: [try XCTUnwrap(b.myMemberID)], relayURL: relayURL)
    try await waitUntil("Bob joins the group") {
      b.groups.first?.memberIdentities.contains(b.myID) == true
    }
    let group = try XCTUnwrap(a.groups.first)
    try a.sendGroupMessage("probe", in: group, replyToMessageID: nil, linkPreview: nil)
    try await waitUntil("Bob receives a group message") {
      self.groupTexts(b, group.groupID).contains("probe")
    }
    let consume = b.groupRelay.onMessage
    var signals = 0
    b.groupRelay.onMessage = { ciphertext, requestID in
      if requestID.hasPrefix("relay-group-signal-") { signals += 1 }
      return consume?(ciphertext, requestID) ?? .retry
    }

    try a.executeCore(
      PigeonCoreCommand(
        id: "typing:\(UUID().uuidString.lowercased())",
        body: .sendGroupTyping(groupID: group.groupID, typing: true)))
    try await waitUntil("Bob's open group connection gets the signal") { signals == 1 }
    try await waitUntil("Bob's core applies it and Bob sees Alice typing") {
      b.typers(in: .group(group.groupID)) == [a.myID]
    }
    try await waitUntil("Alice's core takes the typing item as delivered") {
      !self.pendingOutbound(a).contains { $0.delivery == .live }
    }
  }
}

extension LiveRelayTests {
  private func secondRelayURL() throws -> URL {
    guard let value = ProcessInfo.processInfo.environment["PIGEON_LIVE_SECOND_RELAY_URL"],
      let url = URL(string: value)
    else {
      throw XCTSkip("PIGEON_LIVE_SECOND_RELAY_URL is not set. Run scripts/live-relay-test.sh.")
    }
    return url
  }

  private func openGroup(on admin: SessionManager) async throws -> PigeonGroupState {
    try await admin.createGroup(name: "Open birds", memberIDs: [], relayURL: relayURL)
    let group = try XCTUnwrap(admin.groups.first)
    try await waitUntil("the group registers with the relay") {
      admin.pendingGroupRegistrationIDs.isEmpty
    }
    return group
  }

  private func publicInvite(
    for group: PigeonGroupState, on admin: SessionManager
  ) throws -> GroupInviteLink {
    let invite = try admin.createGroupInvite(
      groupID: group.groupID, publicMode: true, expiresAt: .now + 3_600)
    return try XCTUnwrap(GroupInviteLink(scanned: try XCTUnwrap(invite.shareURL?.absoluteString)))
  }

  private func join(
    _ joiner: SessionManager, through link: GroupInviteLink, group: PigeonGroupState
  ) async throws {
    try joiner.requestGroupInviteJoin(link)
    try await waitUntil("the joiner fetches its Welcome drop and joins") {
      joiner.groups.contains {
        $0.groupID == group.groupID && $0.memberIdentities.contains(joiner.myID)
      }
    }
  }

  func launch(_ name: String) throws -> SessionManager {
    let seed = randomSeed()
    let identity = try IdentityManager(store: InMemoryKeyStore(seed: seed))
    let manager = SessionManager(identity: identity)
    manager.useSeededScopedKeys(seed)
    let store = EncryptedStore(
      key: SymmetricKey(size: .bits256), fileName: "live-\(name)-\(UUID().uuidString).store")
    stores.append(store)
    sessions.append(manager)
    try manager.attachStore(store)
    manager.setMyName(name)
    manager.setAppActive(true)
    return manager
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

  private func waitUntil(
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

  private func pendingOutbound(_ manager: SessionManager) -> [PigeonCoreOutboundItem] {
    (try? manager.coreClient?.stateSnapshot().pendingOutbound) ?? []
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
