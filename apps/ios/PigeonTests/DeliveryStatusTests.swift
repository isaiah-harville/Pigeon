import CryptoKit
import XCTest

@testable import Pigeon

@MainActor
final class DeliveryStatusTests: XCTestCase {

  func testOnlyUndispatchedMessagesTimeOut() {
    let window: TimeInterval = 30
    XCTAssertTrue(DeliveryStatus.sending.timedOut(age: 31, window: window))
    XCTAssertFalse(DeliveryStatus.sending.timedOut(age: 29, window: window), "still within window")
    XCTAssertFalse(DeliveryStatus.sent.timedOut(age: 10_000, window: window))
    XCTAssertFalse(DeliveryStatus.delivered.timedOut(age: 10_000, window: window))
    XCTAssertFalse(DeliveryStatus.failed.timedOut(age: 10_000, window: window))
  }

  func testRetentionRetiresOnlyUnackedMessages() {
    let week: TimeInterval = 7 * 24 * 60 * 60
    XCTAssertTrue(DeliveryStatus.sending.expired(age: week + 1, retention: week))
    XCTAssertTrue(DeliveryStatus.sent.expired(age: week + 1, retention: week))
    XCTAssertTrue(DeliveryStatus.failed.expired(age: week + 1, retention: week))
    XCTAssertFalse(DeliveryStatus.sent.expired(age: week - 1, retention: week), "within window")
    XCTAssertFalse(DeliveryStatus.delivered.expired(age: week * 10, retention: week))
    XCTAssertFalse(DeliveryStatus.expired.expired(age: week * 10, retention: week), "terminal")
  }

  func testPendingIsDerivedFromDeliveryState() {
    XCTAssertTrue(message(.sending).pending)
    XCTAssertTrue(message(.sent).pending, "awaiting ack is still unacknowledged")
    XCTAssertTrue(message(.failed).pending, "a failed message must keep being resent")
    XCTAssertFalse(message(.delivered).pending)
    XCTAssertFalse(message(.expired).pending, "a retired message has left the resend queue")
    XCTAssertFalse(
      ChatMessage(mine: false, text: "in").pending, "received messages are never pending")
  }

  func testStatusSurvivesCodableRoundTrip() async throws {
    for status in [DeliveryStatus.sending, .sent, .delivered, .failed, .expired] {
      let decoded = try roundTrip(message(status))
      XCTAssertEqual(decoded.delivery, status)
    }
  }

  func testLegacyPendingHistoryMigrates() async throws {
    XCTAssertEqual(try decodeLegacy(mine: true, pending: true).delivery, .sent)
    XCTAssertEqual(try decodeLegacy(mine: true, pending: false).delivery, .delivered)
    XCTAssertNil(
      try decodeLegacy(mine: false, pending: false).delivery, "inbound carries no status")
  }

  func testFailIfStillSendingOnlyTouchesSendingMessages() {
    let store = ConversationStore()
    let contact = Data([0x01])
    let sending = message(.sending)
    let sent = message(.sent)
    store.record(sending, for: contact, ephemeral: false)
    store.record(sent, for: contact, ephemeral: false)

    store.failIfStillSending(messageID: sending.id, contactID: contact)
    store.failIfStillSending(messageID: sent.id, contactID: contact)

    XCTAssertEqual(store.delivery(messageID: sending.id, contactID: contact), .failed)
    XCTAssertEqual(
      store.delivery(messageID: sent.id, contactID: contact), .sent, "dispatched: untouched")
  }

  func testDeliveredMessageDropsOutOfTheResendQueue() {
    let store = ConversationStore()
    let contact = Data([0x02])
    let msg = message(.sent)
    store.record(msg, for: contact, ephemeral: false)
    XCTAssertEqual(store.pending(for: contact).count, 1)

    store.setDelivery(.delivered, messageID: msg.id, contactID: contact)
    XCTAssertTrue(store.pending(for: contact).isEmpty, "an acked message is no longer resent")
  }

  func testStaleUnackedMessagesExpireOutOfTheQueue() {
    let store = ConversationStore()
    let contact = Data([0x03])
    let week: TimeInterval = 7 * 24 * 60 * 60
    var old = message(.sent)
    old.date = Date().addingTimeInterval(-(week + 60))
    let fresh = message(.sent)
    store.record(old, for: contact, ephemeral: false)
    store.record(fresh, for: contact, ephemeral: false)

    XCTAssertTrue(store.expireStale(retention: week, now: Date()) { _ in true })

    XCTAssertEqual(store.delivery(messageID: old.id, contactID: contact), .expired)
    XCTAssertEqual(store.delivery(messageID: fresh.id, contactID: contact), .sent, "still fresh")
    XCTAssertEqual(
      store.pending(for: contact).map(\.id), [fresh.id], "the expired one left the queue")
  }

  func testDeliveredMessagesNeverExpire() {
    let store = ConversationStore()
    let contact = Data([0x04])
    var acked = message(.delivered)
    acked.date = Date().addingTimeInterval(-30 * 24 * 60 * 60)
    store.record(acked, for: contact, ephemeral: false)

    XCTAssertFalse(
      store.expireStale(retention: 7 * 24 * 60 * 60, now: Date()) { _ in true }, "nothing to retire"
    )
    XCTAssertEqual(store.delivery(messageID: acked.id, contactID: contact), .delivered)
  }

  func testAResentMessageGetsAFullDeliveryWindow() async throws {
    let store = ConversationStore()
    let contact = Data([0x05])
    let week: TimeInterval = 7 * 24 * 60 * 60
    let now = Date()
    var old = message(.expired)
    old.date = now.addingTimeInterval(-(week + 60))
    store.record(old, for: contact, ephemeral: false)

    store.markResending(messageID: old.id, contactID: contact, now: now)

    XCTAssertFalse(
      store.expireStale(retention: week, now: now.addingTimeInterval(60)) { _ in true })
    XCTAssertEqual(store.delivery(messageID: old.id, contactID: contact), .sending)
    let relaunched = try roundTrip(try XCTUnwrap(store.message(id: old.id, for: contact)))
    XCTAssertEqual(
      relaunched.lastSentAt.timeIntervalSince(now), 0, accuracy: 1, "a relaunch keeps the window")
  }

  func testSentMessageBecomesDeliveredOnAck() async throws {
    let bus = TestBus()
    let keyA = SymmetricKey(size: .bits256)
    let keyB = SymmetricKey(size: .bits256)
    wipeStoreFamily(keyA, "dsA.store")
    wipeStoreFamily(keyB, "dsB.store")
    defer {
      wipeStoreFamily(keyA, "dsA.store")
      wipeStoreFamily(keyB, "dsB.store")
    }

    let a = try await launchSession(seed: randomSeed(), key: keyA, file: "dsA.store", bus: bus)
    let b = try await launchSession(seed: randomSeed(), key: keyB, file: "dsB.store", bus: bus)

    b.addContact(try contactCard(a), admission: .verifiedInPerson)
    await bus.settle()
    a.addContact(try contactCard(b), admission: .verifiedInPerson)
    await bus.settle()
    let peer = try XCTUnwrap(a.contacts.first { $0.id == b.memberID })

    a.send("hello", to: peer)
    await bus.settle()

    let mine = try XCTUnwrap(a.messages(with: peer).last { $0.mine && !$0.system })
    XCTAssertEqual(mine.delivery, .delivered, "the responder's ack proves delivery")
  }

  private func message(_ status: DeliveryStatus) -> ChatMessage {
    ChatMessage(mine: true, text: "m", delivery: status, system: false)
  }

  private func roundTrip(_ message: ChatMessage) throws -> ChatMessage {
    try JSONDecoder().decode(ChatMessage.self, from: JSONEncoder().encode(message))
  }

  private func decodeLegacy(mine: Bool, pending: Bool) throws -> ChatMessage {
    let json = """
      {"id":"\(UUID().uuidString)","mine":\(mine),"text":"x","pending":\(pending)}
      """
    return try JSONDecoder().decode(ChatMessage.self, from: Data(json.utf8))
  }
}
