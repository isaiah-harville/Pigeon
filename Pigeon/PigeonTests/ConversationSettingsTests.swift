import XCTest

@testable import Pigeon

final class ConversationSettingsTests: XCTestCase {
  private let chat = ConversationID.direct(Data([0x01]))
  private let now = Date(timeIntervalSince1970: 1_000_000)

  func testEachMuteDurationEndsAtItsOffsetAndAlwaysNeverEnds() {
    XCTAssertEqual(MuteDuration.oneHour.mutedUntil(from: now), now.addingTimeInterval(3_600))
    XCTAssertEqual(MuteDuration.eightHours.mutedUntil(from: now), now.addingTimeInterval(28_800))
    XCTAssertEqual(MuteDuration.oneWeek.mutedUntil(from: now), now.addingTimeInterval(604_800))
    XCTAssertEqual(MuteDuration.always.mutedUntil(from: now), .distantFuture)
  }

  func testTimedMuteLapsesOnItsOwnAndUnmuteEndsItEarly() {
    var book = ConversationSettingsBook()
    book.mute(chat, for: .oneHour, now: now)

    XCTAssertTrue(book.isMuted(chat, at: now.addingTimeInterval(3_599)))
    XCTAssertFalse(book.isMuted(chat, at: now.addingTimeInterval(3_600)))

    book.mute(chat, for: .always, now: now)
    XCTAssertTrue(book.isMuted(chat, at: now.addingTimeInterval(10 * 365 * 86_400)))
    book.unmute(chat)
    XCTAssertFalse(book.isMuted(chat, at: now))
  }

  func testMuteIsPerConversation() {
    var book = ConversationSettingsBook()
    let group = ConversationID.group(Data([0x01]))
    book.mute(group, for: .always, now: now)

    XCTAssertTrue(book.isMuted(group, at: now))
    XCTAssertFalse(book.isMuted(chat, at: now), "a group and a contact with equal ids differ")
  }

  func testUnreadCountsOnlyMessagesAfterTheReadMarker() {
    var book = ConversationSettingsBook()
    let earlier = [now, now.addingTimeInterval(1)]
    XCTAssertEqual(book[chat].unreadCount(incomingDates: earlier), 2, "nothing read yet")

    XCTAssertTrue(book.markRead(chat, incomingDates: earlier, now: now.addingTimeInterval(2)))
    let later = earlier + [now.addingTimeInterval(5)]

    XCTAssertEqual(book[chat].unreadCount(incomingDates: later), 1)
  }

  func testMarkingReadWithNothingUnreadChangesNothing() {
    var book = ConversationSettingsBook()

    XCTAssertFalse(book.markRead(chat, incomingDates: [], now: now))
    XCTAssertEqual(book, ConversationSettingsBook())
  }

  func testMarkedUnreadShowsOneUntilTheChatIsRead() {
    var book = ConversationSettingsBook()
    book.markRead(chat, incomingDates: [now], now: now)
    book.markUnread(chat)

    XCTAssertEqual(book[chat].unreadCount(incomingDates: [now]), 1)
    XCTAssertTrue(book.markRead(chat, incomingDates: [now], now: now))
    XCTAssertEqual(book[chat].unreadCount(incomingDates: [now]), 0)
  }

  func testSeedingMarksExistingHistoryReadButKeepsMarkersAlreadySet() {
    let other = ConversationID.group(Data([0x02]))
    var book = ConversationSettingsBook()
    book.markRead(other, incomingDates: [now], now: now)

    book.seedReadMarkers(latestIncoming: [chat: now, other: now.addingTimeInterval(60)])

    XCTAssertEqual(book[chat].unreadCount(incomingDates: [now]), 0)
    XCTAssertEqual(book[other].lastReadAt, now)
  }

  func testStorageKeyRoundTripsAndRejectsUnknownKinds() {
    let group = ConversationID.group(Data([0xAB, 0xCD]))
    XCTAssertEqual(ConversationID(storageKey: chat.storageKey), chat)
    XCTAssertEqual(ConversationID(storageKey: group.storageKey), group)
    XCTAssertNil(ConversationID(storageKey: "channel:AQ=="))
    XCTAssertNil(ConversationID(storageKey: "direct:not base64"))
  }
}
