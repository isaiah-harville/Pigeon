import PigeonClientSDK
import XCTest

@testable import Pigeon

@MainActor
final class CloudHistoryTests: CloudHistoryTestCase {
  func testNothingReachesICloudUntilTheUserTurnsItOn() async throws {
    let phone = try phone()
    phone.quiet = .zero
    for _ in 1...2 {
      let session = try await phone.launch()
      let bob = try session.contacts.first ?? addBob(to: session)
      session.send("hello", to: bob)
      session.setAppActive(true)
      try await iCloud(session).sync()
      try await Task.sleep(for: .milliseconds(50))
      XCTAssertEqual(try iCloud(session).mode, .off)
      session.releaseEngine()
    }
    let calls = await cloud.calls
    XCTAssertEqual(calls, 0)
  }

  func testAnotherPhoneShowsTheOldMessagesAndVouchesForNobody() async throws {
    let old = try await phone().launch()
    let bob = try addBob(to: old)
    old.send("hello", to: bob)
    try await iCloud(old).turnOn()
    XCTAssertNil(try iCloud(old).problem)
    XCTAssertNotNil(try iCloud(old).settings.lastSynced)

    let new = try await newPhoneSees()

    XCTAssertEqual(texts(new, bob.id), ["hello"])
    XCTAssertTrue(new.contacts.isEmpty)
    XCTAssertEqual(new.unreadCount(.direct(bob.id)), 0)
  }

  func testANewMessageFollowsByItself() async throws {
    let phone = try phone()
    phone.quiet = .zero
    let old = try await phone.launch()
    let bob = try addBob(to: old)
    try await iCloud(old).turnOn()
    old.send("later", to: bob)
    try await eventually { await self.cloud.entryCount >= 2 }
    try await iCloud(old).sync()

    let new = try await newPhoneSees()
    XCTAssertEqual(texts(new, bob.id), ["later"])
  }

  func testEveryFailureIsShownAndNoneStopsAChat() async throws {
    let old = try await phone().launch()
    let bob = try addBob(to: old)
    let failures: [(HistoryStoreError, CloudHistory.Problem?)] = [
      (.SignedOut, .signedOut), (.Full, .full), (.Erased, .erased),
      (.Busy(retryAfterMs: 60_000), nil), (.Unavailable(message: "no network"), nil),
    ]
    var sent: [String] = []
    try await iCloud(old).turnOn()
    for (failure, problem) in failures {
      await cloud.fail(with: failure)
      sent.append("during \(failure)")
      old.send(sent.last!, to: bob)
      try await iCloud(old).sync()
      XCTAssertEqual(try iCloud(old).problem, problem, "\(failure)")
      XCTAssertEqual(texts(old, bob.id), sent)
      XCTAssertTrue(old.isPersistenceHealthy)
      await cloud.fail(with: nil)
      try await iCloud(old).sync()
      XCTAssertNil(try iCloud(old).problem, "\(failure)")
    }

    let new = try await newPhoneSees()
    XCTAssertEqual(texts(new, bob.id), sent)
  }

  func testAPhoneWithoutTheKeySaysSoAndShowsTheMessagesOnceItComes() async throws {
    let old = try await phone().launch()
    let bob = try addBob(to: old)
    old.send("hello", to: bob)
    try await iCloud(old).turnOn()
    let otherKeys = FakeCloudKeys()
    let new = try await phone(keys: otherKeys).launch()
    try await iCloud(new).turnOn()
    XCTAssertEqual(try iCloud(new).problem, .waitingForKeys)
    XCTAssertTrue(try otherKeys.allKeys().isEmpty, "it makes no key of its own")

    for key in try keys.allKeys() { try otherKeys.addKey(id: Data(key.prefix(8)), key: key) }
    try await iCloud(new).sync()

    XCTAssertNil(try iCloud(new).problem)
    XCTAssertEqual(texts(new, bob.id), ["hello"])
  }

  func testALockedKeychainHoldsUpNothingAndIsNoProblem() async throws {
    let phone = try phone()
    var session = try await phone.launch()
    let bob = try addBob(to: session)
    try await iCloud(session).turnOn()
    session.releaseEngine()
    keys.lockPhone(true)

    session = try await phone.launch()
    session.send("while locked", to: bob)
    try await iCloud(session).sync()
    XCTAssertNil(try iCloud(session).problem)
    XCTAssertTrue(session.isPersistenceHealthy)

    keys.lockPhone(false)
    try await iCloud(session).sync()
    let new = try await newPhoneSees()
    XCTAssertEqual(texts(new, bob.id), ["while locked"])
  }

  func testAStoreThatNeverAnswersHoldsUpNeitherUnlockNorChats() async throws {
    let phone = try phone()
    var session = try await phone.launch()
    let bob = try addBob(to: session)
    try await iCloud(session).turnOn()
    session.releaseEngine()
    await cloud.hold()

    session = try await phone.launch()
    XCTAssertTrue(session.isUnlocked)
    let before = await cloud.calls
    try await eventually { await self.cloud.calls >= before }
    session.send("meanwhile", to: bob)
    XCTAssertEqual(texts(session, bob.id), ["meanwhile"])
    await cloud.release()
    session.releaseEngine()
  }

  func testAnotherAppleAccountGetsNothingUntilTheUserAgrees() async throws {
    let phone = try phone()
    var session = try await phone.launch()
    let bob = try addBob(to: session)
    session.send("hello", to: bob)
    try await iCloud(session).turnOn()
    session.releaseEngine()
    await cloud.erase()
    try await cloud.restore()
    await cloud.signIn(as: "grace")

    session = try await phone.launch()
    try await iCloud(session).sync()
    XCTAssertEqual(try iCloud(session).problem, .otherAccount)
    var count = await cloud.entryCount
    XCTAssertEqual(count, 0)
    XCTAssertEqual(texts(session, bob.id), ["hello"])

    try await iCloud(session).uploadAgain()
    XCTAssertNil(try iCloud(session).problem)
    count = await cloud.entryCount
    XCTAssertGreaterThan(count, 0)
  }

  func testAHistoryErasedInSettingsComesBackOnlyWhenTheUserSaysSo() async throws {
    let session = try await phone().launch()
    let bob = try addBob(to: session)
    session.send("hello", to: bob)
    try await iCloud(session).turnOn()
    await cloud.erase()
    try await iCloud(session).sync()
    XCTAssertEqual(try iCloud(session).problem, .erased)
    var count = await cloud.entryCount
    XCTAssertEqual(count, 0)

    try await iCloud(session).uploadAgain()
    count = await cloud.entryCount
    XCTAssertGreaterThan(count, 0)

    await cloud.erase()
    try await iCloud(session).sync()
    try iCloud(session).stopSyncing()
    XCTAssertEqual(try iCloud(session).mode, .off)
    XCTAssertFalse(try iCloud(session).settings.mayHoldCopy)
    XCTAssertEqual(texts(session, bob.id), ["hello"])
  }

  func testMessagesThatCameBeforeASyncStoppedAreShown() async throws {
    let old = try await phone().launch()
    let bob = try addBob(to: old)
    old.send("hello", to: bob)
    try await iCloud(old).turnOn()
    let new = try await phone().launch()
    new.send("from here", to: try addBob(to: new))
    await cloud.fill(true)

    try await iCloud(new).turnOn()
    XCTAssertEqual(try iCloud(new).problem, .full)
    XCTAssertEqual(texts(new, bob.id), ["hello"])

    old.send("later", to: bob)
    await cloud.fill(false)
    try await iCloud(old).sync()
    let calls = await cloud.calls
    try await iCloud(new).sync()
    let needed = await cloud.calls - calls
    XCTAssertEqual(texts(new, bob.id), ["hello", "later"])

    for allowed in 1..<needed {
      old.send("after \(allowed)", to: bob)
      try await iCloud(old).sync()
      new.send("mine \(allowed)", to: try XCTUnwrap(new.contacts.first))
      await cloud.stop(after: allowed)
      try await iCloud(new).sync()
      await cloud.stop(after: nil)
      try await iCloud(new).sync()
      XCTAssertEqual(texts(new, bob.id).last, "after \(allowed)")
    }
  }

  func testNothingSyncsWhileConnectivityIsOff() async throws {
    let session = try await phone().launch()
    let bob = try addBob(to: session)
    try await iCloud(session).turnOn()
    session.setConnectivityEnabled(false)
    let before = await cloud.calls
    session.send("not yet", to: bob)
    try await iCloud(session).sync()
    let after = await cloud.calls
    XCTAssertEqual(before, after)

    XCTAssertEqual(try iCloud(session).problem, .connectionsOff)

    session.setConnectivityEnabled(true)
    try await iCloud(session).sync()
    let new = try await newPhoneSees()
    XCTAssertEqual(texts(new, bob.id), ["not yet"])
  }

  func testASettingThatDoesNotOpenIsOffAndShownAndDoesNotBlockUnlock() async throws {
    let phone = try phone()
    var session = try await phone.launch()
    let bob = try addBob(to: session)
    session.send("hello", to: bob)
    try await iCloud(session).turnOn()
    session.releaseEngine()
    XCTAssertTrue(phone.store.companion(suffix: CloudHistory.settingsSuffix).save("damaged"))

    session = try await phone.launch()

    XCTAssertEqual(try iCloud(session).mode, .off)
    XCTAssertEqual(try iCloud(session).problem, .settingNotRead)
    XCTAssertTrue(try iCloud(session).settings.mayHoldCopy)
    XCTAssertEqual(texts(session, bob.id), ["hello"])
  }

  func testOnlyAPushAboutHistorySyncs() async throws {
    let session = try await phone().launch()
    try await iCloud(session).turnOn()
    let before = await cloud.calls
    let ignored = try await iCloud(session).received(["aps": 1])
    let middle = await cloud.calls
    let taken = try await iCloud(session).received(["history": 1])
    let after = await cloud.calls
    XCTAssertFalse(ignored)
    XCTAssertTrue(taken)
    XCTAssertEqual(before, middle)
    XCTAssertGreaterThan(after, middle)
  }
}

/// Waits for something that another task does.
@MainActor
func eventually(_ condition: () async -> Bool) async throws {
  for _ in 0..<500 {
    if await condition() { return }
    try await Task.sleep(for: .milliseconds(10))
  }
  XCTFail("it did not happen within five seconds")
}
