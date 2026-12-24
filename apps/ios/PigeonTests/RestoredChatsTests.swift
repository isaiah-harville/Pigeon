import PigeonClientSDK
import XCTest

@testable import Pigeon

@MainActor
final class RestoredChatsTests: CloudHistoryTestCase {
  /// A phone that is lost, and the recovery key its owner wrote down.
  private func lostPhone() async throws -> (bob: Contact, key: String) {
    let old = try await phone().launch()
    let bob = try addBob(to: old)
    old.send("hello", to: bob)
    let history = try iCloud(old)
    await history.turnOn()
    let key = try history.makeRecoveryKey()
    try history.confirmRecoveryKey(typed: key)
    await history.sync()
    old.releaseEngine()
    return (bob, key)
  }

  func testARecoveryKeyBringsTheMessagesToACleanPhoneAndVerifiesNobody() async throws {
    let (bob, key) = try await lostPhone()
    let new = try await phone(keys: FakeCloudKeys()).launch()
    let history = try iCloud(new)

    let backup = try await history.findBackup(key: key)
    XCTAssertNotNil(backup.backedUpAtMs)
    XCTAssertEqual(history.mode, .off)
    XCTAssertTrue(new.restoredChats.isEmpty)

    try await history.restore(key: key)
    await history.sync()

    XCTAssertEqual(history.mode, .on)
    XCTAssertNil(history.problem)
    XCTAssertEqual(new.restoredLines(in: .direct(bob.id)).map(\.text), ["hello"])
    XCTAssertEqual(new.restoredChats.map(\.name), ["Bob"])
    XCTAssertTrue(new.contacts.isEmpty)
  }

  func testLookingForABackupLeavesICloudHistoryOff() async throws {
    let (_, key) = try await lostPhone()
    let before = await cloud.entryCount
    let new = try await phone(keys: FakeCloudKeys()).launch()
    let bob = try addBob(to: new)
    _ = try await iCloud(new).findBackup(key: key)
    new.send("only here", to: bob)
    try await iCloud(new).sync()
    let after = await cloud.entryCount
    XCTAssertEqual(after, before)
  }

  func testAKeyThatOpensNothingIsExplainedAndTurnsNothingOn() async throws {
    let (_, key) = try await lostPhone()
    let new = try await phone(keys: FakeCloudKeys()).launch()
    let history = try iCloud(new)
    await assertRefused(history, key: "ABCD") { error in
      guard case .notThatKey = error else { return false }
      return true
    }
    await cloud.fail(with: .SignedOut)
    await assertRefused(history, key: key) { $0 == .signedOut }
    await cloud.fail(with: .Unavailable(message: "no network"))
    await assertRefused(history, key: key) { $0 == .failed }
    await cloud.fail(with: nil)
    await cloud.erase()
    await assertRefused(history, key: key) { $0 == .noBackup }
    XCTAssertEqual(history.mode, .off)
  }

  private func assertRefused(
    _ history: CloudHistory, key: String, line: UInt = #line,
    _ isExpected: (CloudHistory.RecoveryKeyError) -> Bool
  ) async {
    do {
      _ = try await history.findBackup(key: key)
      XCTFail("found a backup", line: line)
    } catch {
      let known = error as? CloudHistory.RecoveryKeyError
      XCTAssertTrue(known.map(isExpected) == true, "\(error)", line: line)
    }
  }

  func testARestoreThatWasCutShortCanBeDoneAgain() async throws {
    let (bob, key) = try await lostPhone()
    let phone = try phone(keys: FakeCloudKeys())
    for calls in 0..<12 {
      let session = try await phone.launch()
      await cloud.stop(after: calls)
      try? await iCloud(session).restore(key: key)
      try await iCloud(session).sync()
      session.releaseEngine()
    }
    await cloud.stop(after: nil)
    let session = try await phone.launch()
    try await iCloud(session).restore(key: key)
    try await eventually {
      session.restoredLines(in: .direct(bob.id)).map(\.text) == ["hello"]
    }
  }

  func testAddingTheContactMovesTheOldMessagesIntoAChat() async throws {
    let old = try await phone().launch()
    let bob = try addBob(to: old)
    old.send("hello", to: bob)
    try await iCloud(old).turnOn()
    let phone = try phone()
    let new = try await phone.launch()
    try await iCloud(new).turnOn()

    let chat = try XCTUnwrap(new.restoredChats.first)
    XCTAssertTrue(new.addContact(from: chat))

    XCTAssertTrue(new.restoredChats.isEmpty)
    let contact = try XCTUnwrap(new.chatContacts.first)
    XCTAssertEqual(contact.id, bob.id)
    XCTAssertFalse(new.isVerifiedInPerson(contact))
    XCTAssertEqual(texts(new, bob.id), ["hello"])
    new.releaseEngine()
    let again = try await phone.launch()
    XCTAssertEqual(texts(again, bob.id), ["hello"])
    XCTAssertFalse(try again.isVerifiedInPerson(XCTUnwrap(again.contacts.first)))
  }

  func testOldChatsAreThereAfterALaunchAndCanBeFoundAndDeleted() async throws {
    let old = try await phone().launch()
    let bob = try addBob(to: old)
    old.send("hello", to: bob)
    try await iCloud(old).turnOn()
    let phone = try phone()
    let first = try await phone.launch()
    try await iCloud(first).turnOn()
    first.releaseEngine()

    let new = try await phone.launch()
    XCTAssertEqual(new.restoredChats.map(\.name), ["Bob"])
    XCTAssertEqual(new.searchChats("hell").hits.map(\.conversation), [.direct(bob.id)])
    XCTAssertEqual(old.restoredChats, [])

    new.deleteRestoredChat(.direct(bob.id))
    XCTAssertTrue(new.restoredChats.isEmpty)
    try await iCloud(new).sync()
    try await iCloud(old).sync()
    XCTAssertEqual(texts(old, bob.id), [])
  }

  func testARequestThatExpiresLeavesTheOldMessagesEverywhere() async throws {
    let old = try await phone().launch()
    let bob = try addBob(to: old)
    old.send("hello", to: bob)
    try await iCloud(old).turnOn()
    let phone = try phone()
    var new = try await phone.launch()
    try await iCloud(new).turnOn()

    let engine = try XCTUnwrap(new.engine)
    var later = ChatMessage(mine: false, text: "it is me again")
    later.sentAt = Date()
    let arrived = try XCTUnwrap(
      later.imported(me: new.memberID.hexEncoded, peer: bob.id.hexEncoded))
    try engine.importHistory(
      import: HistoryImport(messages: [arrived], removed: [], ephemeral: [], notes: []))
    var request = bob
    request.requestState = .incoming
    request.verifiedInPerson = false
    request.introductionReceived = true
    request.requestCreatedAt = Date()
      .addingTimeInterval(-SessionManager.incomingRequestLifetime - 1)
    new.contacts.append(request)
    let waiting = try XCTUnwrap(new.restoredChats.first)
    XCTAssertTrue(waiting.hasRequest)
    XCTAssertEqual(new.restoredLines(in: .direct(bob.id)).map(\.text), ["hello"])
    XCTAssertTrue(new.persist())
    new.releaseEngine()

    new = try await phone.launch()
    XCTAssertTrue(new.contacts.isEmpty)
    XCTAssertEqual(texts(new, bob.id), ["hello"])
    try await iCloud(new).sync()
    try await iCloud(old).sync()
    XCTAssertEqual(texts(old, bob.id), ["hello"])
  }

  func testARestoreFromAFullICloudSaysSoAndGoesOnOnceThereIsRoom() async throws {
    let (bob, key) = try await lostPhone()
    await cloud.fill(true)
    let new = try await phone(keys: FakeCloudKeys()).launch()
    try await iCloud(new).restore(key: key)
    try await iCloud(new).sync()
    XCTAssertEqual(try iCloud(new).problem, .full)

    await cloud.fill(false)
    try await iCloud(new).sync()
    XCTAssertNil(try iCloud(new).problem)
    XCTAssertEqual(new.restoredLines(in: .direct(bob.id)).map(\.text), ["hello"])
  }

  func testADeletionSaysWhichDevicesItReaches() async throws {
    let session = try await phone().launch()
    XCTAssertEqual(session.deletionReach, "this iPhone")
    try await iCloud(session).turnOn()
    XCTAssertTrue(session.deletionReach.hasSuffix("iCloud, and your other devices"))
    try iCloud(session).stopSyncing()
    XCTAssertTrue(session.deletionReach.hasSuffix("if you turn iCloud history back on"))
    try await iCloud(session).deleteCopy()
    XCTAssertTrue(session.deletionReach.hasSuffix("if you turn iCloud history back on"))
  }

  func testTheQuestionWaitsUntilItIsAnswered() async throws {
    let phone = try phone()
    let first = try await phone.launch()
    XCTAssertFalse(try iCloud(first).asksForOldMessages)
    try iCloud(first).askForOldMessages()
    first.releaseEngine()

    let second = try await phone.launch()
    XCTAssertTrue(try iCloud(second).asksForOldMessages)
    try await iCloud(second).turnOn()
    XCTAssertTrue(try iCloud(second).asksForOldMessages)
    try iCloud(second).stopAskingForOldMessages()
    second.releaseEngine()

    let third = try await phone.launch()
    XCTAssertFalse(try iCloud(third).asksForOldMessages)
    XCTAssertEqual(try iCloud(third).mode, .on)
  }
}
