import CryptoKit
import PigeonFFI
import XCTest

@testable import Pigeon

@MainActor
final class BlockingEntryPointTests: XCTestCase {
  private func launchPair(_ name: String) throws -> (alice: SessionManager, bob: SessionManager) {
    let bus = TestBus()
    let (keyA, keyB) = (SymmetricKey(size: .bits256), SymmetricKey(size: .bits256))
    wipeStoreFamily(keyA, "\(name)-a.store")
    wipeStoreFamily(keyB, "\(name)-b.store")
    let alice = try launchSession(seed: randomSeed(), key: keyA, file: "\(name)-a.store", bus: bus)
    let bob = try launchSession(seed: randomSeed(), key: keyB, file: "\(name)-b.store", bus: bus)
    alice.setMyName("Alice")
    bob.setMyName("Bob")
    return (alice, bob)
  }

  func testBlockingAGroupMemberWhoIsNotAContactRefusesTheirRequest() throws {
    let (alice, bob) = try launchPair("block-member")

    bob.blockGroupMember(rootIdentity: alice.myID)

    XCTAssertTrue(bob.isBlocked(memberID: alice.memberID))
    XCTAssertEqual(
      bob.blockedContacts.map(\.displayName), ["Member \(alice.myID.prefix(3).hexEncoded)"])
    XCTAssertTrue(alice.addContact(try contactCard(bob), admission: .outgoingRequest))
    let bobOnAlice = try XCTUnwrap(alice.contacts.first { $0.id == bob.memberID })
    alice.send("Hi Bob", to: bobOnAlice)

    XCTAssertTrue(bob.incomingMessageRequests.isEmpty)
    XCTAssertNil(bob.contacts.first { $0.id == alice.memberID })
  }

  func testBlockingAGroupMemberWhoIsAContactForgetsTheChatAndKeepsTheirName() throws {
    let (alice, bob) = try launchPair("block-member-contact")
    bob.addContact(try contactCard(alice), admission: .verifiedInPerson)
    alice.addContact(try contactCard(bob), admission: .verifiedInPerson)
    let bobOnAlice = try XCTUnwrap(alice.contacts.first { $0.id == bob.memberID })
    alice.send("hello", to: bobOnAlice)
    let aliceOnBob = try XCTUnwrap(bob.contacts.first { $0.id == alice.memberID })
    XCTAssertFalse(bob.messages(with: aliceOnBob).isEmpty)

    bob.blockGroupMember(rootIdentity: alice.myID)

    XCTAssertEqual(bob.blockedContacts.map(\.displayName), ["Alice"])
    XCTAssertEqual(bob.groupMemberName(alice.myID), "Alice", "a blocked member keeps their name")
    XCTAssertNil(bob.contacts.first { $0.id == alice.memberID })
    XCTAssertTrue(bob.messages(with: aliceOnBob).isEmpty)

    bob.unblockContact(id: alice.memberID)
    XCTAssertFalse(bob.isBlocked(memberID: alice.memberID))
  }
}
