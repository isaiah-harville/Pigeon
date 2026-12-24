import Foundation
import XCTest

@testable import Pigeon

/// Times a chat of 10,000 messages with the real engine. Run it with
/// `TEST_RUNNER_PIGEON_MEASURE=1`; it asserts nothing about speed.
@MainActor
final class LongHistoryTests: XCTestCase {
  private static let count = 10_000

  func testMeasureALongHistory() async throws {
    guard ProcessInfo.processInfo.environment["PIGEON_MEASURE"] != nil else {
      throw XCTSkip("Set TEST_RUNNER_PIGEON_MEASURE=1 to measure.")
    }
    let connectivity = ConnectivitySettings.isEnabled
    ConnectivitySettings.setEnabled(false)
    defer { ConnectivitySettings.setEnabled(connectivity) }
    let state = try ReleasedState.fixture("2.6.2")
    try state.install()
    defer { try? wipeStoreFamily(state.store(io: .live())) }
    try fill(state)

    let clock = ContinuousClock()
    func report(_ what: String, _ duration: Duration) {
      let milliseconds =
        Double(duration.components.attoseconds) / 1e15
        + Double(duration.components.seconds) * 1_000
      print("MEASURED \(what): \(String(format: "%.1f", milliseconds)) ms")
    }
    func median(_ what: String, _ rounds: Int, _ body: () throws -> Void) rethrows {
      var times: [Duration] = []
      for _ in 0..<rounds { times.append(try clock.measure(body)) }
      report(what, times.sorted()[rounds / 2])
    }

    for round in ["first unlock", "unlock", "unlock", "unlock"] {
      let session = try state.session()
      let start = clock.now
      try await session.attachStore(try state.store(io: .live()))
      report(round, clock.now - start)
      XCTAssertGreaterThanOrEqual(
        session.conversationStore.messages(for: state.bob).count, Self.count)
      session.releaseEngine()
    }
    let session = try state.session()
    try await session.attachStore(try state.store(io: .live()))
    defer { session.releaseEngine() }
    let bob = try XCTUnwrap(session.contacts.first { $0.id == state.bob })
    median("open the chat", 21) {
      _ = session.messages(with: bob).count
      session.markDisplayed(.direct(bob.id))
    }
    median("search", 11) { _ = session.searchChats("message 77") }
    median("send", 21) { session.send("one more", to: bob) }
    let last = try XCTUnwrap(session.messages(with: bob).last)
    median("a delivery mark", 21) {
      session.setDelivery(.sent, messageID: last.id, contactID: bob.id)
      session.setDelivery(.delivered, messageID: last.id, contactID: bob.id)
      XCTAssertTrue(session.persist())
    }
    XCTAssertTrue(session.isPersistenceHealthy)
  }

  private func fill(_ state: ReleasedState) throws {
    let store = try state.store(io: .live())
    var saved = try XCTUnwrap(store.load(PersistedState.self))
    let start = Date().addingTimeInterval(-Double(Self.count) * 600)
    saved.conversations[state.bob.base64EncodedString()] = (0..<Self.count).map { index in
      var message = ChatMessage(
        mine: index.isMultiple(of: 2),
        text: "message \(index), and enough words after it to be as long as people write",
        delivery: index.isMultiple(of: 2) ? .delivered : nil, system: false)
      message.date = start.addingTimeInterval(Double(index) * 600)
      return message
    }
    XCTAssertTrue(store.save(saved))
  }
}
