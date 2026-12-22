import CryptoKit
import XCTest

@testable import Pigeon

@MainActor
final class ConversationMuteTests: XCTestCase {
  private struct Pair {
    let alice: SessionManager
    let bob: SessionManager
    var aliceOnBob: Contact { bob.contacts.first { $0.id == alice.memberID }! }
    var bobOnAlice: Contact { alice.contacts.first { $0.id == bob.memberID }! }
    var chatOnBob: ConversationID { .direct(alice.memberID) }
  }

  private func makePair(_ name: String) throws -> Pair {
    let bus = TestBus()
    let (keyA, keyB) = (SymmetricKey(size: .bits256), SymmetricKey(size: .bits256))
    wipeStoreFamily(keyA, "\(name)-a.store")
    wipeStoreFamily(keyB, "\(name)-b.store")
    let alice = try launchSession(seed: randomSeed(), key: keyA, file: "\(name)-a.store", bus: bus)
    let bob = try launchSession(seed: randomSeed(), key: keyB, file: "\(name)-b.store", bus: bus)
    bob.addContact(try contactCard(alice), admission: .verifiedInPerson)
    alice.addContact(try contactCard(bob), admission: .verifiedInPerson)
    return Pair(alice: alice, bob: bob)
  }

  func testMutedChatRaisesNoNotificationButCountsUnread() throws {
    let pair = try makePair("mute-background")
    var notifications = 0
    pair.bob.onIncomingNotification = { notifications += 1 }
    pair.bob.presenter.setAppActive(false)
    pair.bob.mute(pair.chatOnBob, for: .eightHours)

    pair.alice.send("are you there?", to: pair.bobOnAlice)

    XCTAssertEqual(notifications, 0)
    XCTAssertEqual(pair.bob.unreadCount(pair.chatOnBob), 1)
    XCTAssertTrue(pair.bob.isMuted(pair.chatOnBob))

    pair.bob.unmute(pair.chatOnBob)
    pair.alice.send("hello?", to: pair.bobOnAlice)

    XCTAssertEqual(notifications, 1)
    XCTAssertEqual(pair.bob.unreadCount(pair.chatOnBob), 2)
  }

  func testMutedChatShowsNoInAppBanner() throws {
    let pair = try makePair("mute-foreground")
    pair.bob.mute(pair.chatOnBob, for: .always)

    pair.alice.send("quiet please", to: pair.bobOnAlice)

    XCTAssertNil(pair.bob.banner)
    XCTAssertEqual(pair.bob.unreadCount(pair.chatOnBob), 1)
  }

  func testOpenChatReadsIncomingMessagesAndRaisesNothing() throws {
    let pair = try makePair("mute-open-chat")
    pair.alice.send("first", to: pair.bobOnAlice)
    XCTAssertEqual(pair.bob.unreadCount(pair.chatOnBob), 1)
    XCTAssertNotNil(pair.bob.banner)
    pair.bob.dismissBanner()

    pair.bob.openConversation(pair.chatOnBob)
    XCTAssertEqual(pair.bob.unreadCount(pair.chatOnBob), 0)
    pair.alice.send("second", to: pair.bobOnAlice)

    XCTAssertEqual(pair.bob.unreadCount(pair.chatOnBob), 0)
    XCTAssertNil(pair.bob.banner)
  }

  func testMarkUnreadFlagsAReadChatUntilItIsOpened() throws {
    let pair = try makePair("mute-mark-unread")
    pair.alice.send("read me later", to: pair.bobOnAlice)
    pair.bob.markRead(pair.chatOnBob)

    pair.bob.markUnread(pair.chatOnBob)
    XCTAssertEqual(pair.bob.unreadCount(pair.chatOnBob), 1)

    pair.bob.openConversation(pair.chatOnBob)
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

  func testUpgradingFromAStoreWithoutSettingsLeavesHistoryRead() throws {
    let key = SymmetricKey(size: .bits256)
    let file = "mute-legacy.store"
    wipeStoreFamily(key, file)
    let peer = Data(repeating: 3, count: 48)
    let legacy = PersistedState(
      conversations: [peer.base64EncodedString(): [ChatMessage(mine: false, text: "old")]])
    XCTAssertTrue(EncryptedStore(key: key, fileName: file).save(legacy))

    let session = try launchSession(seed: randomSeed(), key: key, file: file, bus: TestBus())

    XCTAssertEqual(session.unreadCount(.direct(peer)), 0)
  }

  func testMuteAndReadMarkersSurviveRelaunch() throws {
    let bus = TestBus()
    let key = SymmetricKey(size: .bits256)
    let seed = randomSeed()
    wipeStoreFamily(key, "mute-relaunch.store")
    let first = try launchSession(seed: seed, key: key, file: "mute-relaunch.store", bus: bus)
    let chat = ConversationID.group(Data(repeating: 7, count: 32))
    first.mute(chat, for: .always)

    let relaunched = try launchSession(seed: seed, key: key, file: "mute-relaunch.store", bus: bus)

    XCTAssertTrue(relaunched.isMuted(chat))
  }
}
