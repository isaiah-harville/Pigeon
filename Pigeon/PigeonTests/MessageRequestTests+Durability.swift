import CryptoKit
import PigeonFFI
import XCTest

@testable import Pigeon

// swiftlint:disable identifier_name
extension MessageRequestTests {
  func testBlockedIdentityCannotCreateAnotherRequestAndCanBeUnblocked() throws {
    let bus = TestBus()
    let keyA = SymmetricKey(size: .bits256)
    let keyB = SymmetricKey(size: .bits256)
    wipeStoreFamily(keyA, "requests-block-a.store")
    wipeStoreFamily(keyB, "requests-block-b.store")
    let a = try launchSession(
      seed: randomSeed(), key: keyA, file: "requests-block-a.store", bus: bus)
    let b = try launchSession(
      seed: randomSeed(), key: keyB, file: "requests-block-b.store", bus: bus)

    try addRemoteCard(of: b, to: a)
    a.send("intro", to: try XCTUnwrap(a.contacts.first { $0.id == b.memberID }))
    let request = try XCTUnwrap(b.contacts.first { $0.id == a.memberID })
    b.blockContact(request)

    XCTAssertTrue(b.blockedContactIDs.contains(a.memberID))
    XCTAssertFalse(b.contacts.contains { $0.id == a.memberID })
    a.send("blocked retry", to: try XCTUnwrap(a.contacts.first { $0.id == b.memberID }))
    XCTAssertFalse(b.contacts.contains { $0.id == a.memberID })

    b.unblockContact(id: a.memberID)
    XCTAssertFalse(b.blockedContactIDs.contains(a.memberID))
  }

  func testRequestAndBlockedIdentitiesSurviveRelaunch() throws {
    let bus = TestBus()
    let keyA = SymmetricKey(size: .bits256)
    let keyB = SymmetricKey(size: .bits256)
    let fileA = "requests-persist-a.store"
    let fileB = "requests-persist-b.store"
    wipeStoreFamily(keyA, fileA)
    wipeStoreFamily(keyB, fileB)
    let seedA = randomSeed()
    let seedB = randomSeed()
    let a = try launchSession(seed: seedA, key: keyA, file: fileA, bus: bus)
    let b = try launchSession(seed: seedB, key: keyB, file: fileB, bus: bus)

    try addRemoteCard(of: b, to: a)
    a.send("intro", to: try XCTUnwrap(a.contacts.first { $0.id == b.memberID }))
    let request = try XCTUnwrap(b.contacts.first { $0.id == a.memberID })
    XCTAssertEqual(request.requestState, .incoming)
    b.blockContact(request)

    bus.disconnect(b.myID)
    let relaunched = try launchSession(seed: seedB, key: keyB, file: fileB, bus: bus)
    XCTAssertTrue(relaunched.blockedContactIDs.contains(a.memberID))
  }

  func testOutgoingIntroductionLimitSurvivesConversationDeletionAndRelaunch() throws {
    let bus = TestBus()
    let keyA = SymmetricKey(size: .bits256)
    let keyB = SymmetricKey(size: .bits256)
    let fileA = "requests-intro-limit-a.store"
    let fileB = "requests-intro-limit-b.store"
    wipeStoreFamily(keyA, fileA)
    wipeStoreFamily(keyB, fileB)
    let seedA = randomSeed()
    let a = try launchSession(seed: seedA, key: keyA, file: fileA, bus: bus)
    let b = try launchSession(seed: randomSeed(), key: keyB, file: fileB, bus: bus)

    try addRemoteCard(of: b, to: a)
    let bOnA = try XCTUnwrap(a.contacts.first { $0.id == b.memberID })
    a.send("only introduction", to: bOnA)
    a.deleteConversation(with: bOnA)
    XCTAssertFalse(a.canSendMessage(to: bOnA))
    try addRemoteCard(of: b, to: a)
    XCTAssertFalse(
      a.canSendMessage(to: try XCTUnwrap(a.contacts.first { $0.id == b.memberID })),
      "re-importing the same contact link must not reset the introduction limit")

    bus.disconnect(a.myID)
    let relaunched = try launchSession(seed: seedA, key: keyA, file: fileA, bus: bus)
    let restored = try XCTUnwrap(relaunched.contacts.first { $0.id == b.memberID })
    XCTAssertFalse(relaunched.canSendMessage(to: restored))
  }
}
// swiftlint:enable identifier_name
