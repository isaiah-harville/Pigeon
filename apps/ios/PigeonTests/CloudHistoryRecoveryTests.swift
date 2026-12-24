import PigeonClientSDK
import UIKit
import XCTest

@testable import Pigeon

@MainActor
final class CloudHistoryRecoveryTests: CloudHistoryTestCase {
  func testAKeyIsInUseOnceItIsTypedBackAndSynced() async throws {
    let history = try iCloud(try await phone().launch())
    await history.turnOn()
    XCTAssertEqual(history.recovery?.phase, .off)

    let key = try history.makeRecoveryKey()
    history.followRecovery()
    XCTAssertEqual(history.recovery?.awaitsConfirmation, true)
    var copies = await cloud.copyCount
    XCTAssertEqual(copies, 0)

    try history.confirmRecoveryKey(typed: key.lowercased().replacing("-", with: " "))
    await history.sync()
    XCTAssertEqual(history.recovery?.phase, .on)
    XCTAssertEqual(history.recovery?.needsSync, false)
    XCTAssertNotNil(history.recovery?.backedUpAtMs)
    copies = await cloud.copyCount
    XCTAssertGreaterThan(copies, 0)
  }

  func testATypingMistakeIsExplainedAndUsesNothing() async throws {
    let history = try iCloud(try await phone().launch())
    await history.turnOn()
    let key = try history.makeRecoveryKey()

    XCTAssertThrowsError(try history.confirmRecoveryKey(typed: String(key.dropLast()))) { error in
      XCTAssertEqual(
        error as? CloudHistory.RecoveryKeyError,
        .notThatKey(
          "A recovery key has 56 characters, and this has 55; compare it with what you wrote "
            + "down."))
    }
    XCTAssertEqual(history.recovery?.phase, .off)
  }

  func testWhileICloudHistoryIsOffThereIsNoKeyToMake() async throws {
    let history = try iCloud(try await phone().launch())
    XCTAssertNil(history.recovery)
    XCTAssertThrowsError(try history.makeRecoveryKey())
    let calls = await cloud.calls
    XCTAssertEqual(calls, 0)
  }

  func testTurningTheKeyOffKeepsTheHistoryInICloud() async throws {
    let session = try await phone().launch()
    session.send("hello", to: try addBob(to: session))
    let history = try iCloud(session)
    await history.turnOn()
    try history.confirmRecoveryKey(typed: try history.makeRecoveryKey())
    await history.sync()

    try history.turnOffRecoveryKey()
    await history.sync()

    XCTAssertEqual(history.recovery?.phase, .off)
    let entries = await cloud.entryCount
    XCTAssertGreaterThan(entries, 0)
  }

  func testACopiedKeyStaysOnThePhoneAndGoesAway() throws {
    let pasteboard = UIPasteboard.withUniqueName()
    defer { UIPasteboard.remove(withName: pasteboard.name) }
    RecoveryKeyPasteboard.copy("ABCD-EFGH", to: pasteboard, now: Date())
    XCTAssertEqual(pasteboard.string, "ABCD-EFGH")
    RecoveryKeyPasteboard.copy(
      "ABCD-EFGH", to: pasteboard, now: Date(timeIntervalSinceNow: -RecoveryKeyPasteboard.lifetime))
    XCTAssertNil(pasteboard.string)
  }

  func testCleanSlateErasesNothingUntilICloudIsEmpty() async throws {
    let session = try await phone().launch()
    let bob = try addBob(to: session)
    session.send("hello", to: bob)
    try await iCloud(session).turnOn()
    await cloud.fail(with: .Unavailable(message: "no network"))
    do {
      try await session.deleteHistoryFromICloud()
      XCTFail("the copy is still there")
    } catch {
      guard case CleanSlateError.notDeletedFromICloud = error else {
        return XCTFail("unexpected \(error)")
      }
    }
    XCTAssertEqual(try iCloud(session).mode, .deleting)

    await cloud.fail(with: nil)
    try await session.deleteHistoryFromICloud()
    let isEmpty = await cloud.isEmpty
    XCTAssertTrue(isEmpty)
    XCTAssertEqual(texts(session, bob.id), ["hello"])
  }

  func testTheWarningNamesTheSizeAndWhetherItFits() {
    let none = CloudHistory.sizeWarning(
      files: HistoryFileSize(inICloud: 0, onPhone: 0), freeBytes: 1)
    XCTAssertFalse(none.contains("photos"))
    let fits = CloudHistory.sizeWarning(
      files: HistoryFileSize(inICloud: 2_000_000, onPhone: 2_000_000), freeBytes: 10_000_000_000)
    XCTAssertTrue(fits.contains("2 MB"))
    XCTAssertFalse(fits.contains("room"))
    let tooLarge = CloudHistory.sizeWarning(
      files: HistoryFileSize(inICloud: 2_000_000, onPhone: 2_000_000), freeBytes: 1_000_000)
    XCTAssertTrue(tooLarge.contains("does not have room"))
    let onceMore = CloudHistory.sizeWarning(
      files: HistoryFileSize(inICloud: 2_000_000, onPhone: 0), freeBytes: 1_000_000)
    XCTAssertTrue(onceMore.contains("2 MB"))
    XCTAssertFalse(onceMore.contains("room"))
  }
}
