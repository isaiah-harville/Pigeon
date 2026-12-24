import PigeonClientSDK
import XCTest

@testable import Pigeon

/// Turning iCloud history on and off, cut short at every point.
@MainActor
final class CloudHistoryStoppingTests: CloudHistoryTestCase {
  func testStoppingLeavesTheCopyAndSendsNothingMore() async throws {
    let phone = try phone()
    phone.quiet = .zero
    var session = try await phone.launch()
    let bob = try addBob(to: session)
    session.send("before", to: bob)
    try await iCloud(session).turnOn()
    try iCloud(session).stopSyncing()
    let copy = await cloud.entryCount
    let calls = await cloud.calls

    session.send("after", to: bob)
    session.releaseEngine()
    session = try await phone.launch()
    session.send("later", to: bob)
    try await Task.sleep(for: .milliseconds(50))

    XCTAssertEqual(texts(session, bob.id), ["before", "after", "later"])
    XCTAssertTrue(try iCloud(session).settings.mayHoldCopy)
    let left = await cloud.entryCount
    let made = await cloud.calls
    XCTAssertEqual(left, copy)
    XCTAssertEqual(made, calls)
  }

  func testStoppingInTheMiddleOfASyncEndsIt() async throws {
    let session = try await phone().launch()
    let bob = try addBob(to: session)
    session.send("hello", to: bob)
    await cloud.hold()
    let history = try iCloud(session)
    let on = Task { await history.turnOn() }
    try await eventually { await self.cloud.calls > 0 }

    history.stopSyncing()
    await cloud.release()
    await on.value

    let isEmpty = await cloud.isEmpty
    XCTAssertTrue(isEmpty)
    XCTAssertEqual(history.mode, .off)
    XCTAssertNil(history.problem)
  }

  func testDeletingKeepsTheMessagesOnEveryPhone() async throws {
    let old = try await phone().launch()
    let bob = try addBob(to: old)
    old.send("hello", to: bob)
    try await iCloud(old).turnOn()
    let new = try await newPhoneSees()

    try await iCloud(old).deleteCopy()

    XCTAssertEqual(try iCloud(old).mode, .off)
    XCTAssertFalse(try iCloud(old).settings.mayHoldCopy)
    XCTAssertFalse(try iCloud(old).settings.sendsAllAgain)
    let isEmpty = await cloud.isEmpty
    XCTAssertTrue(isEmpty)
    try await iCloud(new).sync()
    XCTAssertEqual(texts(old, bob.id), ["hello"])
    XCTAssertEqual(texts(new, bob.id), ["hello"])
  }

  func testADeletionCutShortAnywhereGoesOnAtTheNextLaunch() async throws {
    var cuts = 0
    for calls in 0..<20 {
      let phone = try phone()
      var session = try await phone.launch()
      let bob = try addBob(to: session)
      session.send("hello", to: bob)
      try await iCloud(session).turnOn()
      await cloud.stop(after: calls)
      try await iCloud(session).deleteCopy()
      let finished = try iCloud(session).mode == .off
      if !finished {
        cuts += 1
        XCTAssertEqual(try iCloud(session).mode, .deleting)
        XCTAssertEqual(try iCloud(session).problem, .notDeletedYet)
      }
      session.releaseEngine()
      await cloud.stop(after: nil)

      session = try await phone.launch()
      try await eventually { (try? self.iCloud(session).mode) == .off }
      let isEmpty = await cloud.isEmpty
      XCTAssertTrue(isEmpty, "after \(calls) calls")
      XCTAssertEqual(texts(session, bob.id), ["hello"])
      session.releaseEngine()
      if finished { break }
    }
    XCTAssertGreaterThan(cuts, 2)
  }

  func testAFirstSyncCutShortAnywhereGoesOnAtTheNextLaunch() async throws {
    var cuts = 0
    for calls in 0..<20 {
      let phone = try phone()
      var session = try await phone.launch()
      let bob = try addBob(to: session)
      session.send("hello", to: bob)
      await cloud.stop(after: calls)
      try await iCloud(session).turnOn()
      let finished = try iCloud(session).settings.lastSynced != nil
      if !finished { cuts += 1 }
      session.releaseEngine()
      await cloud.stop(after: nil)

      session = try await phone.launch()
      XCTAssertEqual(try iCloud(session).mode, .on)
      try await iCloud(session).sync()
      XCTAssertEqual(texts(session, bob.id), ["hello"])
      let new = try await newPhoneSees()
      XCTAssertEqual(texts(new, bob.id), ["hello"], "after \(calls) calls")
      session.releaseEngine()
      new.releaseEngine()
      if finished { break }
    }
    XCTAssertGreaterThan(cuts, 2)
  }

  func testAChoiceThatIsNotSavedChangesNothingAndIsShown() async throws {
    let phone = try phone()
    let session = try await phone.launch()
    session.send("hello", to: try addBob(to: session))
    let settings = try settingsFile(of: phone)
    try FileManager.default.createDirectory(at: settings, withIntermediateDirectories: true)
    try await iCloud(session).turnOn()
    XCTAssertEqual(try iCloud(session).mode, .off)
    XCTAssertEqual(try iCloud(session).problem, .settingNotSaved)
    let calls = await cloud.calls
    XCTAssertEqual(calls, 0)

    try FileManager.default.removeItem(at: settings)
    try await iCloud(session).turnOn()
    XCTAssertEqual(try iCloud(session).mode, .on)
    try FileManager.default.removeItem(at: settings)
    try FileManager.default.createDirectory(at: settings, withIntermediateDirectories: true)
    try await iCloud(session).deleteCopy()
    XCTAssertEqual(try iCloud(session).mode, .on)
    XCTAssertEqual(try iCloud(session).problem, .settingNotSaved)
    let isEmpty = await cloud.isEmpty
    XCTAssertFalse(isEmpty)
  }

  private func settingsFile(of phone: CloudPhone) throws -> URL {
    let engine = try XCTUnwrap(phone.store.engineDirectory)
    return engine.deletingLastPathComponent()
      .appendingPathComponent("phone.store" + CloudHistory.settingsSuffix)
  }

  func testTurningOnAgainSendsWhatAnotherPhoneDeletedMeanwhile() async throws {
    let one = try await phone().launch()
    let bob = try addBob(to: one)
    one.send("hello", to: bob)
    try await iCloud(one).turnOn()
    let two = try await newPhoneSees()
    try await iCloud(two).deleteCopy()

    try iCloud(one).stopSyncing()
    try await iCloud(one).turnOn()

    XCTAssertFalse(try iCloud(one).settings.sendsAllAgain)
    let new = try await newPhoneSees()
    XCTAssertEqual(texts(new, bob.id), ["hello"])
  }

  func testTurningOnAfterAnErasureSendsAllEvenIfAnotherPhoneBeganAnew() async throws {
    let one = try await phone().launch()
    let bob = try addBob(to: one)
    one.send("hello", to: bob)
    try await iCloud(one).turnOn()
    await cloud.erase()
    try await iCloud(one).sync()
    XCTAssertEqual(try iCloud(one).problem, .erased)
    try iCloud(one).stopSyncing()
    let two = try await phone().launch()
    try await iCloud(two).turnOn()
    try await iCloud(two).uploadAgain()

    try await iCloud(one).turnOn()

    XCTAssertNil(try iCloud(one).problem)
    let new = try await newPhoneSees()
    XCTAssertEqual(texts(new, bob.id), ["hello"])
  }

  func testAMessageDeletedElsewhereGoesEvenWhenThisPhoneShowsItDifferently() async throws {
    let one = try await phone().launch()
    let bob = try addBob(to: one)
    one.send("hello", to: bob)
    try await iCloud(one).turnOn()
    let two = try await newPhoneSees()
    let shown = try XCTUnwrap(two.conversationStore.messages(for: bob.id).first)
    two.conversationStore.changeUnheld(messageID: shown.id, contactID: bob.id) { message in
      message.text = "changed here"
    }
    XCTAssertTrue(two.persist())

    let kept = try XCTUnwrap(one.conversationStore.messages(for: bob.id).first?.kept)
    try XCTUnwrap(one.engine).deleteHistoryMessage(message: kept.message)
    try await iCloud(one).sync()
    try await iCloud(two).sync()

    XCTAssertEqual(texts(two, bob.id), [])
  }

  func testADeletionGoesOnWhenTheEngineRestartsUnderIt() async throws {
    let session = try await phone().launch()
    session.send("hello", to: try addBob(to: session))
    try await iCloud(session).turnOn()
    await cloud.hold()
    let before = await cloud.calls
    let deletion = Task { try await iCloud(session).deleteCopy() }
    try await eventually { await self.cloud.calls > before }
    session.releaseEngine()
    try await session.restartEngine()
    await cloud.release()
    try await deletion.value
    let history = try iCloud(session)
    try await eventually { history.mode == .off }
    let isEmpty = await cloud.isEmpty
    XCTAssertTrue(isEmpty)
  }

  func testADeletionNeverTouchesAnotherAccountAndCanBeGivenUp() async throws {
    let session = try await phone().launch()
    let bob = try addBob(to: session)
    session.send("hello", to: bob)
    try await iCloud(session).turnOn()
    let copy = await cloud.entryCount
    await cloud.signIn(as: "grace")

    try await iCloud(session).deleteCopy()
    XCTAssertEqual(try iCloud(session).problem, .copyInOtherAccount)
    let left = await cloud.entryCount
    XCTAssertEqual(left, copy)

    try iCloud(session).stopSyncing()
    XCTAssertEqual(try iCloud(session).mode, .off)
    XCTAssertTrue(try iCloud(session).settings.mayHoldCopy)
  }
}
