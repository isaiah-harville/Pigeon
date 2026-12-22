import CryptoKit
import XCTest

@testable import Pigeon

@MainActor
final class ConversationMuteTests: XCTestCase {
  @MainActor
  private struct Pair {
    let bus: TestBus
    let alice: SessionManager
    let bob: SessionManager
    var aliceOnBob: Contact { bob.contacts.first { $0.id == alice.memberID }! }
    var bobOnAlice: Contact { alice.contacts.first { $0.id == bob.memberID }! }
    var chatOnBob: ConversationID { .direct(alice.memberID) }
  }

  private func makePair(_ name: String) async throws -> Pair {
    let bus = TestBus()
    let (keyA, keyB) = (SymmetricKey(size: .bits256), SymmetricKey(size: .bits256))
    wipeStoreFamily(keyA, "\(name)-a.store")
    wipeStoreFamily(keyB, "\(name)-b.store")
    let alice = try await launchSession(
      seed: randomSeed(), key: keyA, file: "\(name)-a.store", bus: bus)
    let bob = try await launchSession(
      seed: randomSeed(), key: keyB, file: "\(name)-b.store", bus: bus)
    bob.addContact(try contactCard(alice), admission: .verifiedInPerson)
    await bus.settle()
    alice.addContact(try contactCard(bob), admission: .verifiedInPerson)
    await bus.settle()
    return Pair(bus: bus, alice: alice, bob: bob)
  }

  func testMutedChatRaisesNoNotificationButCountsUnread() async throws {
    let pair = try await makePair("mute-background")
    var notifications = 0
    pair.bob.onIncomingNotification = { notifications += 1 }
    pair.bob.presenter.setAppActive(false)
    pair.bob.mute(pair.chatOnBob, for: .eightHours)

    pair.alice.send("are you there?", to: pair.bobOnAlice)
    await pair.bus.settle()

    XCTAssertEqual(notifications, 0)
    XCTAssertEqual(pair.bob.unreadCount(pair.chatOnBob), 1)
    XCTAssertTrue(pair.bob.isMuted(pair.chatOnBob))

    pair.bob.unmute(pair.chatOnBob)
    pair.alice.send("hello?", to: pair.bobOnAlice)
    await pair.bus.settle()

    XCTAssertEqual(notifications, 1)
    XCTAssertEqual(pair.bob.unreadCount(pair.chatOnBob), 2)
  }

  func testMutedChatShowsNoInAppBanner() async throws {
    let pair = try await makePair("mute-foreground")
    pair.bob.mute(pair.chatOnBob, for: .always)

    pair.alice.send("quiet please", to: pair.bobOnAlice)
    await pair.bus.settle()

    XCTAssertNil(pair.bob.banner)
    XCTAssertEqual(pair.bob.unreadCount(pair.chatOnBob), 1)
  }

  func testOpenChatReadsIncomingMessagesAndRaisesNothing() async throws {
    let pair = try await makePair("mute-open-chat")
    pair.alice.send("first", to: pair.bobOnAlice)
    await pair.bus.settle()
    XCTAssertEqual(pair.bob.unreadCount(pair.chatOnBob), 1)
    XCTAssertNotNil(pair.bob.banner)
    pair.bob.dismissBanner()

    pair.bob.openConversation(pair.chatOnBob)
    await pair.bus.settle()
    XCTAssertEqual(pair.bob.unreadCount(pair.chatOnBob), 0)
    pair.alice.send("second", to: pair.bobOnAlice)
    await pair.bus.settle()

    XCTAssertEqual(pair.bob.unreadCount(pair.chatOnBob), 0)
    XCTAssertNil(pair.bob.banner)
  }

  func testMarkUnreadFlagsAReadChatUntilItIsOpened() async throws {
    let pair = try await makePair("mute-mark-unread")
    pair.alice.send("read me later", to: pair.bobOnAlice)
    await pair.bus.settle()
    pair.bob.markRead(pair.chatOnBob)

    pair.bob.markUnread(pair.chatOnBob)
    XCTAssertEqual(pair.bob.unreadCount(pair.chatOnBob), 1)

    pair.bob.openConversation(pair.chatOnBob)
    await pair.bus.settle()
    XCTAssertEqual(pair.bob.unreadCount(pair.chatOnBob), 0)
  }

  func testRelayAlertIsHiddenOnlyWhileTheAppReadsMessagesItself() {
    XCTAssertEqual(MessageNotifier.presentation(isRelayPush: true, appHandlesIncoming: true), [])
    XCTAssertEqual(
      MessageNotifier.presentation(isRelayPush: true, appHandlesIncoming: false),
      [.banner, .sound, .list], "locked or in the background, the generic alert still shows")
    XCTAssertEqual(
      MessageNotifier.presentation(isRelayPush: false, appHandlesIncoming: true),
      [.banner, .sound, .list])
  }

  func testUpgradingFromAStoreWithoutSettingsLeavesHistoryRead() async throws {
    let key = SymmetricKey(size: .bits256)
    let file = "mute-legacy.store"
    wipeStoreFamily(key, file)
    let peer = Data(repeating: 3, count: 48)
    let legacy = PersistedState(
      conversations: [peer.base64EncodedString(): [ChatMessage(mine: false, text: "old")]])
    XCTAssertTrue(EncryptedStore(key: key, fileName: file).save(legacy))

    let session = try await launchSession(seed: randomSeed(), key: key, file: file, bus: TestBus())

    XCTAssertEqual(session.unreadCount(.direct(peer)), 0)
  }

  func testMuteAndReadMarkersSurviveRelaunch() async throws {
    let bus = TestBus()
    let key = SymmetricKey(size: .bits256)
    let seed = randomSeed()
    wipeStoreFamily(key, "mute-relaunch.store")
    let first = try await launchSession(seed: seed, key: key, file: "mute-relaunch.store", bus: bus)
    let chat = ConversationID.group(Data(repeating: 7, count: 32))
    first.mute(chat, for: .always)

    let relaunched = try await launchSession(
      seed: seed, key: key, file: "mute-relaunch.store", bus: bus)

    XCTAssertTrue(relaunched.isMuted(chat))
  }
}
