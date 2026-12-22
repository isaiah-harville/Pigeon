import CryptoKit
import PigeonFFI
import XCTest

@testable import Pigeon

// swiftlint:disable identifier_name
extension MessageRequestTests {
  func testBlockedIdentityCannotCreateAnotherRequestAndCanBeUnblocked() async throws {
    let bus = TestBus()
    let keyA = SymmetricKey(size: .bits256)
    let keyB = SymmetricKey(size: .bits256)
    wipeStoreFamily(keyA, "requests-block-a.store")
    wipeStoreFamily(keyB, "requests-block-b.store")
    let a = try await launchSession(
      seed: randomSeed(), key: keyA, file: "requests-block-a.store", bus: bus)
    let b = try await launchSession(
      seed: randomSeed(), key: keyB, file: "requests-block-b.store", bus: bus)

    try await addRemoteCard(of: b, to: a, on: bus)
    a.send("intro", to: try XCTUnwrap(a.contacts.first { $0.id == b.memberID }))
    await bus.settle()
    let request = try XCTUnwrap(b.contacts.first { $0.id == a.memberID })
    b.blockContact(request)
    await bus.settle()

    XCTAssertTrue(b.blockedContactIDs.contains(a.memberID))
    XCTAssertFalse(b.contacts.contains { $0.id == a.memberID })
    a.send("blocked retry", to: try XCTUnwrap(a.contacts.first { $0.id == b.memberID }))
    await bus.settle()
    XCTAssertFalse(b.contacts.contains { $0.id == a.memberID })

    b.unblockContact(id: a.memberID)
    await bus.settle()
    XCTAssertFalse(b.blockedContactIDs.contains(a.memberID))
  }

  func testBlockedIdentityCannotReopenAChatOrStallOtherDelivery() async throws {
    let bus = TestBus()
    let keys = (0..<3).map { _ in SymmetricKey(size: .bits256) }
    let files = ["requests-reopen-a.store", "requests-reopen-b.store", "requests-reopen-c.store"]
    for (key, file) in zip(keys, files) { wipeStoreFamily(key, file) }
    let a = try await launchSession(seed: randomSeed(), key: keys[0], file: files[0], bus: bus)
    let b = try await launchSession(seed: randomSeed(), key: keys[1], file: files[1], bus: bus)
    let c = try await launchSession(seed: randomSeed(), key: keys[2], file: files[2], bus: bus)

    try await addRemoteCard(of: b, to: a, on: bus)
    a.send("intro", to: try XCTUnwrap(a.contacts.first { $0.id == b.memberID }))
    await bus.settle()
    b.blockContact(try XCTUnwrap(b.contacts.first { $0.id == a.memberID }))
    await bus.settle()

    a.removeContact(try XCTUnwrap(a.contacts.first { $0.id == b.memberID }))
    await bus.settle()
    try await addRemoteCard(of: b, to: a, on: bus)
    a.send("after the block", to: try XCTUnwrap(a.contacts.first { $0.id == b.memberID }))
    await bus.settle()

    XCTAssertFalse(b.contacts.contains { $0.id == a.memberID })
    XCTAssertFalse(
      bus.state(of: b).contacts.keys.contains(a.memberID.hexEncoded),
      "the engine must not open a chat with a blocked identity")

    try await addRemoteCard(of: b, to: c, on: bus)
    c.send("hello", to: try XCTUnwrap(c.contacts.first { $0.id == b.memberID }))
    await bus.settle()
    let fromC = try XCTUnwrap(b.contacts.first { $0.id == c.memberID })
    XCTAssertEqual(b.messages(with: fromC).filter { !$0.system }.map(\.text), ["hello"])
  }

  func testRequestAndBlockedIdentitiesSurviveRelaunch() async throws {
    let bus = TestBus()
    let keyA = SymmetricKey(size: .bits256)
    let keyB = SymmetricKey(size: .bits256)
    let fileA = "requests-persist-a.store"
    let fileB = "requests-persist-b.store"
    wipeStoreFamily(keyA, fileA)
    wipeStoreFamily(keyB, fileB)
    let seedA = randomSeed()
    let seedB = randomSeed()
    let a = try await launchSession(seed: seedA, key: keyA, file: fileA, bus: bus)
    let b = try await launchSession(seed: seedB, key: keyB, file: fileB, bus: bus)

    try await addRemoteCard(of: b, to: a, on: bus)
    a.send("intro", to: try XCTUnwrap(a.contacts.first { $0.id == b.memberID }))
    await bus.settle()
    let request = try XCTUnwrap(b.contacts.first { $0.id == a.memberID })
    XCTAssertEqual(request.requestState, .incoming)
    b.blockContact(request)
    await bus.settle()

    bus.disconnect(b)
    let relaunched = try await launchSession(seed: seedB, key: keyB, file: fileB, bus: bus)
    XCTAssertTrue(relaunched.blockedContactIDs.contains(a.memberID))
  }

  func testOutgoingIntroductionLimitSurvivesConversationDeletionAndRelaunch() async throws {
    let bus = TestBus()
    let keyA = SymmetricKey(size: .bits256)
    let keyB = SymmetricKey(size: .bits256)
    let fileA = "requests-intro-limit-a.store"
    let fileB = "requests-intro-limit-b.store"
    wipeStoreFamily(keyA, fileA)
    wipeStoreFamily(keyB, fileB)
    let seedA = randomSeed()
    let a = try await launchSession(seed: seedA, key: keyA, file: fileA, bus: bus)
    let b = try await launchSession(seed: randomSeed(), key: keyB, file: fileB, bus: bus)

    try await addRemoteCard(of: b, to: a, on: bus)
    let bOnA = try XCTUnwrap(a.contacts.first { $0.id == b.memberID })
    a.send("only introduction", to: bOnA)
    await bus.settle()
    a.deleteConversation(with: bOnA)
    XCTAssertFalse(a.canSendMessage(to: bOnA))
    try await addRemoteCard(of: b, to: a, on: bus)
    XCTAssertFalse(
      a.canSendMessage(to: try XCTUnwrap(a.contacts.first { $0.id == b.memberID })),
      "re-importing the same contact link must not reset the introduction limit")

    bus.disconnect(a)
    let relaunched = try await launchSession(seed: seedA, key: keyA, file: fileA, bus: bus)
    let restored = try XCTUnwrap(relaunched.contacts.first { $0.id == b.memberID })
    XCTAssertFalse(relaunched.canSendMessage(to: restored))
  }
}
// swiftlint:enable identifier_name
