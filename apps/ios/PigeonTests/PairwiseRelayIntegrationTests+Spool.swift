import CryptoKit
import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

/// Mail the notification extension took off the relay exists only in the
/// spool, so the app must read it without being left and reopened, and before
/// a move erases it.
extension PairwiseRelayIntegrationTests {
  private struct Pair {
    let alice: SessionManager
    let bob: SessionManager
    let bobStore: EncryptedStore
    /// Makes every later write to Bob's store fail.
    let failWrites: () -> Void
    let bobOnAlice: Contact
    let aliceOnBob: Contact
    let spool: MailboxSpool
  }

  private func withPair(_ body: (Pair) async throws -> Void) async throws {
    let aliceKey = SymmetricKey(size: .bits256)
    let bobKey = SymmetricKey(size: .bits256)
    let aliceFile = "spool-alice-\(UUID().uuidString).store"
    let bobFile = "spool-bob-\(UUID().uuidString).store"
    let directory = FileManager.default.temporaryDirectory
      .appendingPathComponent("spool-\(UUID().uuidString)", isDirectory: true)
    defer {
      wipeStoreFamily(aliceKey, aliceFile)
      try? FileManager.default.removeItem(at: directory)
    }
    let alice = try launch(EncryptedStore(key: aliceKey, fileName: aliceFile))
    var writesFail = false
    let bobStore = EncryptedStore(
      key: bobKey,
      url: FileManager.default.temporaryDirectory.appendingPathComponent(bobFile),
      io: EncryptedStoreIO(
        write: { data, target, options in
          if writesFail { throw CocoaError(.fileWriteOutOfSpace) }
          try data.write(to: target, options: options)
        },
        remove: { try FileManager.default.removeItem(at: $0) }))
    let bob = try launch(bobStore)
    alice.setMyName("Alice")
    bob.setMyName("Bob")
    let bobOnAlice = try addInPerson(bob, to: alice)
    let aliceOnBob = try addInPerson(alice, to: bob)
    try settle(alice, bob)
    let spool = MailboxSpool(directory: directory)
    bob.mailboxSpool = spool
    try await body(
      Pair(
        alice: alice, bob: bob, bobStore: bobStore, failWrites: { writesFail = true },
        bobOnAlice: bobOnAlice, aliceOnBob: aliceOnBob, spool: spool))
  }

  private func spoolMessage(_ text: String, _ pair: Pair) throws {
    pair.alice.send(text, to: pair.bobOnAlice)
    for frame in try relayFrames(from: pair.alice, to: pair.bob) { try pair.spool.store(frame) }
  }

  private func texts(_ pair: Pair) -> [String] {
    pair.bob.messages(with: pair.aliceOnBob).filter { !$0.system }.map(\.text)
  }

  func testARelayPushShowsAMessageTheExtensionTookWhileTheAppIsOpen() async throws {
    try await withPair { pair in
      try spoolMessage("hello", pair)
      let notifier = MessageNotifier()
      notifier.handlesIncomingItself = { true }
      notifier.onRelayPush = { pair.bob.relayPushArrived(lateWriteDelay: .milliseconds(50)) }

      XCTAssertEqual(notifier.received(isRelayPush: true), [])

      XCTAssertEqual(texts(pair), ["hello"])
    }
  }

  func testAPushShownBeforeTheExtensionFinishesWritingStillShowsTheMessage() async throws {
    try await withPair { pair in
      pair.bob.relayPushArrived(lateWriteDelay: .milliseconds(50))
      try spoolMessage("late", pair)
      XCTAssertEqual(texts(pair), [])

      for _ in 0..<100 where texts(pair).isEmpty { try await Task.sleep(for: .milliseconds(20)) }

      XCTAssertEqual(texts(pair), ["late"])
    }
  }

  func testARelayConnectingDrainsTheSpool() async throws {
    try await withPair { pair in
      try spoolMessage("hello", pair)

      pair.bob.flushOnConnectivity()

      XCTAssertEqual(texts(pair), ["hello"])
    }
  }

  func testAMoveReadsTheSpoolBeforeItExportsAndLeavesLaterMailOnTheRelay() async throws {
    try await withPair { pair in
      try spoolMessage("before the move", pair)
      let generation = try XCTUnwrap(pair.bob.coreClient).checkpointGeneration()

      let archive = try pair.bob.prepareIdentityMoveArchive(transferID: UUID())

      XCTAssertEqual(texts(pair), ["before the move"])
      XCTAssertTrue(try pair.spool.isEmpty)
      XCTAssertGreaterThan(archive.checkpoint.generation, generation)
      XCTAssertEqual(
        archive.checkpoint.generation, try pair.bob.coreClient?.checkpointGeneration(),
        "the archive carries the state after the drain")
      XCTAssertThrowsError(
        try pair.spool.store(Data([1])), "the extension must not acknowledge mail it cannot keep"
      ) { XCTAssertEqual($0 as? MailboxSpool.SpoolError, .sealed) }
      XCTAssertTrue(try pair.spool.isEmpty)

      pair.bob.cancelIdentityMove()
      try spoolMessage("after the cancel", pair)
      pair.bob.flushOnConnectivity()
      XCTAssertEqual(texts(pair), ["before the move", "after the cancel"])
    }
  }

  func testAMoveStopsWhenASpooledMessageCannotBeRead() async throws {
    try await withPair { pair in
      try spoolMessage("hello", pair)
      pair.failWrites()

      XCTAssertThrowsError(try pair.bob.prepareIdentityMoveArchive(transferID: UUID()))

      XCTAssertFalse(pair.bob.isIdentityMoveFrozen)
      XCTAssertFalse(try pair.spool.isEmpty, "the only copy stays on the phone")
      XCTAssertNoThrow(try pair.spool.store(Data([1])))
    }
  }

  func testUnlockingAfterACrashDuringAMoveOpensTheSpoolAgain() async throws {
    try await withPair { pair in
      try pair.spool.seal()
      let relaunched = SessionManager(
        identity: pair.bob.identity, relay: nil, pairwiseRelay: nil)
      relaunched.makeCoreIdentityProvider = pair.bob.makeCoreIdentityProvider
      relaunched.mailboxSpool = pair.spool

      try relaunched.attachStore(pair.bobStore)

      XCTAssertNoThrow(try pair.spool.store(Data([1])))
    }
  }

  func testResendDeliversAMessageTheRelayLostAndNeverShowsItTwice() async throws {
    try await withPair { pair in
      pair.alice.send("lost", to: pair.bobOnAlice)
      let lost = try XCTUnwrap(pair.alice.messages(with: pair.bobOnAlice).last)
      dropQueued(pair)
      pair.alice.setDelivery(.expired, messageID: lost.id, contactID: pair.bobOnAlice.id)

      for round in 1...2 {
        pair.alice.resend(lost, to: pair.bobOnAlice)
        let frames = try relayFrames(from: pair.alice, to: pair.bob)
        XCTAssertEqual(frames.count, 1, "resend \(round) sends the message")
        for frame in frames { XCTAssertEqual(pair.bob.receive(frame), .consumed) }
        XCTAssertEqual(texts(pair), ["lost"])
        dropQueued(pair)
      }

      pair.alice.resend(lost, to: pair.bobOnAlice)
      pair.alice.resend(lost, to: pair.bobOnAlice)
      XCTAssertEqual(
        try relayFrames(from: pair.alice, to: pair.bob).count, 1,
        "a message still queued is not queued again")
    }
  }

  private func dropQueued(_ pair: Pair) {
    let queued = (try? pair.alice.coreClient?.stateSnapshot().pendingOutbound) ?? []
    for item in queued { XCTAssertTrue(pair.alice.acknowledgeCoreOutbound(item.id)) }
  }
}
