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
  private var relayURL: URL!
  private var savedRelayURLs: [String]?
  private var savedDisabledRelays: [String]?
  private var stores: [EncryptedStore] = []

  override func setUp() async throws {
    guard let value = ProcessInfo.processInfo.environment["PIGEON_LIVE_RELAY_URL"],
      let url = URL(string: value)
    else {
      throw XCTSkip("PIGEON_LIVE_RELAY_URL is not set. Run scripts/live-relay-test.sh.")
    }
    relayURL = url
    savedRelayURLs = UserDefaults.standard.stringArray(forKey: "pigeon.relay.urls")
    savedDisabledRelays = UserDefaults.standard.stringArray(forKey: "pigeon.relay.disabled")
    RelaySettings.setEntries([
      RelayEntry(url: url, enabled: true),
      RelayEntry(url: RelaySettings.recommendedURL, enabled: false),
    ])
  }

  override func tearDown() async throws {
    stores.forEach(wipeStoreFamily)
    stores = []
    guard relayURL != nil else { return }
    UserDefaults.standard.set(savedRelayURLs, forKey: "pigeon.relay.urls")
    UserDefaults.standard.set(savedDisabledRelays, forKey: "pigeon.relay.disabled")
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
    try a.sendGroupMessage("probe", in: group, replyToMessageID: nil)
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

  func testPublicInviteJoinOverTheRelay() async throws {
    let a = try launch("Alice")
    let c = try launch("Carol")
    try await waitUntil("both mailboxes authenticated") {
      a.relay?.linkState == .online && c.relay?.linkState == .online
    }
    try await a.createGroup(name: "Open birds", memberIDs: [], relayURL: relayURL)
    let group = try XCTUnwrap(a.groups.first)
    try await waitUntil("Alice's group registers with the relay") {
      a.pendingGroupRegistrationIDs.isEmpty
    }

    let invite = try a.createGroupInvite(
      groupID: group.groupID, publicMode: true, expiresAt: .now + 3_600)
    let scanned = try XCTUnwrap(
      GroupInviteLink(scanned: try XCTUnwrap(invite.shareURL?.absoluteString)))
    try c.requestGroupInviteJoin(scanned)

    try await waitUntil("the coordinator sequences Alice's commit adding Carol") {
      a.groups.first { $0.groupID == group.groupID }?.memberIdentities.contains(c.myID) == true
    }

    // The core sends a Welcome only inside a 1:1 chat, and Carol is not Alice's
    // contact, so it holds Carol's Welcome forever. Strict: this fails once the
    // Welcome has a channel, so remove it then.
    XCTExpectFailure("an invite joiner who is not a contact never receives the Welcome")
    let joined =
      (try? await waitUntil("Carol receives the Welcome and joins", timeout: .seconds(20)) {
        c.groups.contains { $0.groupID == group.groupID && $0.memberIdentities.contains(c.myID) }
      }) != nil
    guard joined else { return }

    let carolGroup = try XCTUnwrap(c.groups.first { $0.groupID == group.groupID })
    try c.sendGroupMessage("hello from Carol", in: carolGroup, replyToMessageID: nil)
    try await waitUntil("Alice receives Carol's group message") {
      self.groupTexts(a, group.groupID).contains("hello from Carol")
    }
    let aliceGroup = try XCTUnwrap(a.groups.first { $0.groupID == group.groupID })
    try a.sendGroupMessage("welcome, Carol", in: aliceGroup, replyToMessageID: nil)
    try await waitUntil("Carol receives Alice's group message") {
      self.groupTexts(c, group.groupID).contains("welcome, Carol")
    }
  }
}

extension LiveRelayTests {
  private func launch(_ name: String) throws -> SessionManager {
    let seed = randomSeed()
    let identity = try IdentityManager(store: InMemoryKeyStore(seed: seed))
    let manager = SessionManager(identity: identity)
    manager.useSeededScopedKeys(seed)
    let store = EncryptedStore(
      key: SymmetricKey(size: .bits256), fileName: "live-\(name)-\(UUID().uuidString).store")
    stores.append(store)
    try manager.attachStore(store)
    manager.setMyName(name)
    manager.setAppActive(true)
    return manager
  }

  private func pair(requester: SessionManager, accepter: SessionManager) async throws {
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

  private func texts(_ manager: SessionManager, from peer: SessionManager) -> [String] {
    guard let contact = manager.contacts.first(where: { $0.id == peer.myMemberID }) else {
      return []
    }
    return manager.messages(with: contact).filter { !$0.system }.map(\.text)
  }

  private func groupTexts(_ manager: SessionManager, _ groupID: Data) -> [String] {
    (manager.groupConversations[groupID]?.messages ?? []).compactMap { message in
      if case .message(let text, _) = message.content { return text }
      return nil
    }
  }
}
