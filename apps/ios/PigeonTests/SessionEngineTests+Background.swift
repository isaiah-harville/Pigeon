import CryptoKit
import Foundation
import PigeonClientSDK
import XCTest

@testable import Pigeon

/// Stands in for the notification extension's spool.
final class RecordingBackground: BackgroundReceiving, @unchecked Sendable {
  enum Failure: Error { case unapplied }
  var calls: [String] = []
  var arriving = 0
  var spooled: [Event] = []
  var disableFails = false

  func enable(for _: any MessagingClientProtocol) throws { calls.append("enable") }

  func receive(into engine: any MessagingClientProtocol) throws {
    calls.append("receive")
    (engine as? FakeEngine)?.state.events += spooled
    spooled = []
  }

  func disable(for _: any MessagingClientProtocol) throws {
    if disableFails { throw Failure.unapplied }
    calls.append("disable")
  }

  func drain() async -> Int? {
    defer { arriving = 0 }
    calls.append("drain")
    return arriving
  }

  func erase() throws { calls.append("erase") }
}

extension SessionEngineTests {
  private func locked(_ background: RecordingBackground) throws -> Fixture {
    let fixture = try makeLocked()
    fixture.manager.background = background
    return fixture
  }

  func testAPushWhileLockedStoresMailAndRaisesOneAlertWithoutTheVault() async throws {
    let background = RecordingBackground()
    background.arriving = 2
    let fixture = try locked(background)
    var alerts = 0
    fixture.manager.onIncomingNotification = { alerts += 1 }

    fixture.manager.relayPushArrived(lateWriteDelay: .milliseconds(1))
    try await Task.sleep(for: .milliseconds(100))
    background.arriving = 1
    fixture.manager.relayPushArrived(lateWriteDelay: .milliseconds(1))
    try await Task.sleep(for: .milliseconds(100))

    XCTAssertEqual(alerts, 1)
    XCTAssertNil(fixture.manager.engine)
    XCTAssertEqual(background.calls, ["drain", "drain"])
  }

  func testAWakeThatBroughtNothingRaisesNoAlert() async throws {
    let fixture = try locked(RecordingBackground())
    var alerts = 0
    fixture.manager.onIncomingNotification = { alerts += 1 }
    fixture.manager.drainWhileLocked()
    try await Task.sleep(for: .milliseconds(100))
    XCTAssertEqual(alerts, 0)
  }

  func testStoredMailIsReadAtUnlockAndAfterEveryPush() async throws {
    let background = RecordingBackground()
    let fixture = try locked(background)
    try await fixture.manager.attachStore(fixture.store)
    await fixture.bus.settle()
    XCTAssertEqual(background.calls.first, "receive", "before any relay connects")
    XCTAssertTrue(background.calls.contains("enable"))
    let contact = try await addPeer("Bob", to: fixture)

    background.spooled = [message("from the spool", from: contact)]
    fixture.manager.relayPushArrived(lateWriteDelay: .milliseconds(50))
    XCTAssertEqual(texts(fixture.manager, contact), ["from the spool"])

    background.spooled = [message("written late", from: contact)]
    try await Task.sleep(for: .milliseconds(200))
    XCTAssertEqual(texts(fixture.manager, contact), ["from the spool", "written late"])
  }

  func testTheExtensionStopsWhileConnectivityIsOff() async throws {
    let background = RecordingBackground()
    let fixture = try locked(background)
    try await fixture.manager.attachStore(fixture.store)
    await fixture.bus.settle()
    fixture.manager.setConnectivityEnabled(false)
    await fixture.manager.connections?.settle()
    XCTAssertEqual(background.calls.last, "disable")
  }

  func testTokensAnEarlierVersionRegisteredIsHandedOverBeforeTheCurrentOne() async throws {
    let store = PushRegistrationStore.standard
    let before = store.load()
    defer { store.save(before) }
    var earlier = PushRegistrations()
    earlier.replace(current: "old", relays: [])
    earlier.replace(current: "new", relays: [RelaySettings.recommendedURL])
    store.save(earlier)
    let fixture = try await makeFixture()
    XCTAssertEqual(fixture.state.pushTokens, ["old", "new"])
    XCTAssertEqual(store.load(), PushRegistrations())
  }

  func testEveryTokenAnEarlierVersionLeftBehindIsWithdrawnAndTheCurrentOneIsLast() async throws {
    let store = PushRegistrationStore.standard
    let before = store.load()
    defer { store.save(before) }
    var earlier = PushRegistrations()
    for token in ["b-first", "a-second", "current"] {
      earlier.replace(current: token, relays: [RelaySettings.recommendedURL])
    }
    store.save(earlier)
    let fixture = try await makeFixture()
    XCTAssertEqual(Set(fixture.state.pushTokens.dropLast()), ["b-first", "a-second"])
    XCTAssertEqual(fixture.state.pushTokens.last, "current")
  }

  func testStoredMailIsReadEachTimeARelayConnects() async throws {
    let background = RecordingBackground()
    let fixture = try locked(background)
    try await fixture.manager.attachStore(fixture.store)
    await fixture.bus.settle()
    let contact = try await addPeer("Bob", to: fixture)
    let url = RelaySettings.recommendedURL.absoluteString
    fixture.engine.states = [url: .connecting]
    fixture.manager.handle(.connectionsChanged)
    background.spooled = [message("the extension was faster", from: contact)]
    fixture.manager.handle(.connectionsChanged)
    XCTAssertEqual(texts(fixture.manager, contact), [])

    fixture.engine.states = [url: .online]
    fixture.manager.handle(.connectionsChanged)
    XCTAssertEqual(texts(fixture.manager, contact), ["the extension was faster"])
  }

  func testAMoveThatFailsBeforeItFreezesLetsTheExtensionRunAgain() async throws {
    var failing = false
    let fixture = try makeLocked(
      io: EncryptedStoreIO(
        write: { data, url, options in
          if failing { throw CocoaError(.fileWriteUnknown) }
          try data.write(to: url, options: options)
        }, remove: { try FileManager.default.removeItem(at: $0) }))
    let background = RecordingBackground()
    fixture.manager.background = background
    try await fixture.manager.attachStore(fixture.store)
    await fixture.bus.settle()
    let contact = try await addPeer("Bob", to: fixture)
    fixture.state.events = [message("cannot be saved", from: contact)]
    failing = true
    do {
      _ = try await fixture.manager.prepareIdentityMoveArchive(transferID: UUID())
      XCTFail("the message would be lost")
    } catch {}
    XCTAssertFalse(fixture.manager.isIdentityMoveFrozen)
    XCTAssertEqual(background.calls.suffix(2), ["disable", "enable"])
  }

  func testATokenThatArrivesWhileLockedIsRegisteredAtUnlock() async throws {
    let fixture = try makeLocked()
    fixture.manager.setPushToken("token")
    try await fixture.manager.attachStore(fixture.store)
    XCTAssertEqual(fixture.state.pushTokens.last, "token")
  }

  func testAMoveReadsTheSpoolBeforeItExportsAndThenOnlyACancelStartsAgain() async throws {
    let background = RecordingBackground()
    let fixture = try locked(background)
    try await fixture.manager.attachStore(fixture.store)
    await fixture.bus.settle()

    let archive = try await fixture.manager.prepareIdentityMoveArchive(transferID: UUID())
    let decoded = try IdentityMoveArchive.decode(archive.encode())
    XCTAssertEqual(decoded.engineState, Data(fixture.manager.myID.hexEncoded.utf8))
    XCTAssertTrue(background.calls.contains("disable"))
    XCTAssertFalse(fixture.engine.isStarted())
    fixture.manager.setAppActive(true)
    fixture.manager.setConnectivityEnabled(true)
    await fixture.manager.connections?.settle()
    XCTAssertFalse(fixture.engine.isStarted(), "the setting does not end the freeze")

    fixture.manager.cancelIdentityMove()
    await fixture.manager.connections?.settle()
    XCTAssertFalse(fixture.state.isExported)
    XCTAssertTrue(fixture.engine.isStarted())
  }

  func testAMoveStopsWhenStoredMailCannotBeRead() async throws {
    let background = RecordingBackground()
    let fixture = try locked(background)
    try await fixture.manager.attachStore(fixture.store)
    await fixture.bus.settle()
    background.disableFails = true
    do {
      _ = try await fixture.manager.prepareIdentityMoveArchive(transferID: UUID())
      XCTFail("the stored mail would be lost")
    } catch {}
    XCTAssertFalse(fixture.manager.isIdentityMoveFrozen)
    XCTAssertFalse(fixture.state.isExported)
  }

  func testAPreparedMoveKeepsTheEngineClosedAfterARelaunchUntilItIsCancelled() async throws {
    let fixture = try await makeFixture()
    let journal = IdentityMoveSourceJournal(
      url: FileManager.default.temporaryDirectory
        .appendingPathComponent("move-\(UUID().uuidString).source"))
    let archive = try await fixture.manager.prepareIdentityMoveArchive(transferID: UUID())
    try journal.prepare(
      archive: archive, digest: Data(SHA256.hash(data: archive.encode())),
      identity: fixture.manager.identity)
    fixture.bus.disconnect(fixture.manager)

    let restored = lockedSession(identity: fixture.manager.identity, bus: fixture.bus)
    restored.makeSourceMoveJournal = { journal }
    try await restored.attachStore(fixture.store)
    XCTAssertTrue(restored.isUnlocked)
    XCTAssertTrue(restored.isIdentityMoveFrozen)
    XCTAssertNil(restored.engine)

    try journal.cancelBeforeRetirement(identity: fixture.manager.identity)
    restored.cancelIdentityMove()
    try await Task.sleep(for: .milliseconds(200))
    XCTAssertNotNil(restored.engine)
    XCTAssertFalse(fixture.state.isExported)
  }

  func testAnExportWhoseMoveNeverGotFurtherIsUndoneAtTheNextUnlock() async throws {
    let fixture = try await makeFixture()
    _ = try await fixture.manager.prepareIdentityMoveArchive(transferID: UUID())
    let relaunched = try await fixture.relaunched()
    XCTAssertFalse(fixture.state.isExported)
    XCTAssertFalse(relaunched.isIdentityMoveFrozen)
  }

  func testAnUnreadableMoveRecordBlocksTheUnlock() async throws {
    let fixture = try makeLocked()
    let url = FileManager.default.temporaryDirectory
      .appendingPathComponent("move-corrupt-\(UUID().uuidString).source")
    defer { try? FileManager.default.removeItem(at: url) }
    try Data("corrupt move record".utf8).write(to: url)
    fixture.manager.makeSourceMoveJournal = { IdentityMoveSourceJournal(url: url) }
    do {
      try await fixture.manager.attachStore(fixture.store)
      XCTFail("two phones could run one identity")
    } catch {}
    XCTAssertFalse(fixture.manager.isUnlocked)
  }
}
