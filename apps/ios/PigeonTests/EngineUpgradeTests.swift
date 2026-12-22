import Foundation
import PigeonClientSDK
import XCTest

@testable import Pigeon

/// The first unlock after updating from a released version.
@MainActor
final class EngineUpgradeTests: XCTestCase {
  private var installed: [ReleasedState] = []
  private var connectivity = true

  override func setUp() async throws {
    connectivity = ConnectivitySettings.isEnabled
    ConnectivitySettings.setEnabled(false)
  }

  override func tearDown() async throws {
    ConnectivitySettings.setEnabled(connectivity)
    for state in installed { wipeStoreFamily(try state.store(io: .live())) }
  }

  private func released(_ version: String) throws -> ReleasedState {
    let state = try ReleasedState.fixture(version)
    installed.append(state)
    return state
  }

  func testEverythingSurvivesTheUpdateFromEachReleasedVersion() async throws {
    for version in ["2.4.0", "2.5"] {
      let state = try released(version)
      try state.install()
      for _ in 1...2 {
        let session = try await unlock(state)
        try verify(session, state)
        session.releaseEngine()
      }
    }
  }

  func testAnUpdateKilledAtAnyWriteFinishesAtTheNextUnlock() async throws {
    let state = try released("2.4.0")
    for landing in [false, true] {
      for kill in 1... {
        try state.install()
        let power = PowerCut(at: kill, landing: landing)
        let dying = try session(state)
        try? await dying.attachStore(try state.store(io: power.io))
        dying.releaseEngine()
        guard power.happened else {
          XCTAssertGreaterThan(kill, 3, "the update saves history and ends the old core")
          break
        }
        let after = try await unlock(state)
        try verify(after, state)
        after.releaseEngine()
      }
    }
  }

  /// A save that was killed leaves a sealed copy of the old engine's keys.
  func testOldKeysAreDeletedOnlyOnceTheUpdateIsFinal() async throws {
    let state = try released("2.4.0")
    try state.install()
    let checkpoint = CoreCheckpointStore(appStore: try state.store(io: .live()))
    let old = try XCTUnwrap(checkpoint.load())
    let abandoned = state.file + ".core.sb-1f2e3d4c-Ab12Cd"
    XCTAssertTrue(
      try state.store(io: .live()).companion(suffix: ".core.sb-1f2e3d4c-Ab12Cd").save(1))

    let dying = try session(state)
    try? await dying.attachStore(try state.store(io: PowerCut(at: 1, landing: false).io))
    dying.releaseEngine()
    XCTAssertTrue(try state.filesOnDisk().contains(abandoned))
    XCTAssertEqual(try checkpoint.load(), old)

    try await unlock(state).releaseEngine()
    XCTAssertEqual(
      try state.filesOnDisk().subtracting([state.file + ".media"]),
      [state.file, state.file + ".core", state.file + ".engine"])
    let marker = try XCTUnwrap(checkpoint.load())
    XCTAssertLessThan(marker.bytes.count, 128)
    XCTAssertGreaterThan(marker.generation, old.generation)
  }

  private func session(_ state: ReleasedState) throws -> SessionManager {
    let manager = SessionManager(
      identity: try IdentityManager(store: InMemoryKeyStore(seed: state.seed)), background: nil
    ) { session, store in
      let provider = session.makeCoreIdentityProvider(session.identity)
      session.coreIdentityProvider = provider
      return try await EngineLauncher(
        session: session, store: store, identity: provider
      ).open()
    }
    manager.useSeededScopedKeys(state.seed)
    return manager
  }

  private func unlock(_ state: ReleasedState) async throws -> SessionManager {
    let manager = try session(state)
    try await manager.attachStore(try state.store(io: .live()))
    return manager
  }

  private func verify(_ alice: SessionManager, _ state: ReleasedState) throws {
    XCTAssertEqual(alice.myMemberID, state.myID)
    XCTAssertEqual(alice.myName, "Alice")
    try verifyContacts(alice, state)
    try verifyDirectHistory(alice, state)
    try verifyGroups(alice, state)
  }

  private func verifyContacts(_ alice: SessionManager, _ state: ReleasedState) throws {
    let bob = try contact(state.bob, on: alice)
    XCTAssertTrue(bob.verifiedInPerson)
    XCTAssertTrue(bob.hasOpenChat)
    XCTAssertEqual(alice.safetyNumber(with: bob), state.safetyNumber)
    XCTAssertFalse(try contact(state.carol, on: alice).verifiedInPerson)
    let dave = try contact(state.dave, on: alice)
    XCTAssertEqual(dave.requestState, .outgoing)
    XCTAssertFalse(alice.canSendMessage(to: dave), "the one introduction was already sent")
    XCTAssertEqual(try contact(state.erin, on: alice).requestState, .incoming)
    XCTAssertEqual(alice.contacts.count, 4)
    XCTAssertEqual(alice.blockedContacts.map(\.id), [state.mallory])
    XCTAssertTrue(try XCTUnwrap(alice.engine).isBlocked(memberId: state.mallory.hexEncoded))
    XCTAssertTrue(alice.isMuted(.direct(state.carol)))
    XCTAssertTrue(alice.isPinned(.group(state.birds)))
  }

  private func verifyDirectHistory(_ alice: SessionManager, _ state: ReleasedState) throws {
    let messages = alice.messages(with: try contact(state.bob, on: alice)).filter { !$0.system }
    XCTAssertEqual(
      messages.map(\.text),
      [
        "first contact", "one from Alice", "corrected", "two from Bob", "a photo",
        "queued before the update",
      ])
    guard messages.count == 6 else { return }
    XCTAssertEqual(messages[2].edits?.earlierVersions, ["typo"])
    XCTAssertEqual(messages[4].attachments.map(\.kind), [.photo])
    XCTAssertEqual(messages[5].id.uuidString, state.queuedID)
    XCTAssertNotEqual(messages[5].delivery, .delivered)
  }

  private func verifyGroups(_ alice: SessionManager, _ state: ReleasedState) throws {
    XCTAssertEqual(Set(alice.groups.map(\.name)), ["Birds", "Owls"])
    let birds = try XCTUnwrap(alice.groups.first { $0.groupID == state.birds })
    XCTAssertEqual(birds.owner, state.myID)
    XCTAssertEqual(Set(birds.members), [state.myID, state.bob, state.carol])
    var senders: [String: Data?] = [:]
    for entry in try XCTUnwrap(alice.groupConversations[state.birds]).messages {
      guard case .message(let text, _) = entry.content else { continue }
      XCTAssertNil(senders[text], "\(text) is there once")
      senders[text] = .some(entry.sender)
      XCTAssertEqual(entry.mine, entry.sender == state.myID)
      if text == "Bob in Birds" { XCTAssertEqual(entry.reactions, [state.myID: "🎉"]) }
    }
    XCTAssertEqual(
      senders,
      ["Alice in Birds": state.myID, "Bob in Birds": state.bob, "Carol in Birds": state.carol],
      "history names people the way the engine does")
  }

  private func contact(_ id: Data, on session: SessionManager) throws -> Contact {
    try XCTUnwrap(session.contacts.first { $0.id == id })
  }
}
