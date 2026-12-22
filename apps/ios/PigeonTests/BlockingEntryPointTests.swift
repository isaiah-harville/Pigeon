import CryptoKit
import PigeonFFI
import XCTest

@testable import Pigeon

@MainActor
final class BlockingEntryPointTests: XCTestCase {
  private func launchPair(_ name: String) async throws -> (
    alice: SessionManager, bob: SessionManager, bus: TestBus
  ) {
    let bus = TestBus()
    let (keyA, keyB) = (SymmetricKey(size: .bits256), SymmetricKey(size: .bits256))
    wipeStoreFamily(keyA, "\(name)-a.store")
    wipeStoreFamily(keyB, "\(name)-b.store")
    let alice = try await launchSession(
      seed: randomSeed(), key: keyA, file: "\(name)-a.store", bus: bus)
    let bob = try await launchSession(
      seed: randomSeed(), key: keyB, file: "\(name)-b.store", bus: bus)
    alice.setMyName("Alice")
    await bus.settle()
    bob.setMyName("Bob")
    await bus.settle()
    return (alice, bob, bus)
  }

  func testBlockingAGroupMemberWhoIsNotAContactRefusesTheirRequest() async throws {
    let (alice, bob, bus) = try await launchPair("block-member")

    bob.blockGroupMember(alice.myID)
    await bus.settle()

    XCTAssertTrue(bob.isBlocked(memberID: alice.memberID))
    XCTAssertEqual(
      bob.blockedContacts.map(\.displayName), ["Member \(alice.myID.prefix(3).hexEncoded)"])
    XCTAssertTrue(alice.addContact(try contactCard(bob), admission: .outgoingRequest))
    await bus.settle()
    let bobOnAlice = try XCTUnwrap(alice.contacts.first { $0.id == bob.memberID })
    alice.send("Hi Bob", to: bobOnAlice)
    await bus.settle()

    XCTAssertTrue(bob.incomingMessageRequests.isEmpty)
    XCTAssertNil(bob.contacts.first { $0.id == alice.memberID })
  }

  func testBlockingAGroupMemberWhoIsAContactForgetsTheChatAndKeepsTheirName() async throws {
    let (alice, bob, bus) = try await launchPair("block-member-contact")
    bob.addContact(try contactCard(alice), admission: .verifiedInPerson)
    await bus.settle()
    alice.addContact(try contactCard(bob), admission: .verifiedInPerson)
    await bus.settle()
    let bobOnAlice = try XCTUnwrap(alice.contacts.first { $0.id == bob.memberID })
    alice.send("hello", to: bobOnAlice)
    await bus.settle()
    let aliceOnBob = try XCTUnwrap(bob.contacts.first { $0.id == alice.memberID })
    XCTAssertFalse(bob.messages(with: aliceOnBob).isEmpty)

    bob.blockGroupMember(alice.myID)
    await bus.settle()

    XCTAssertEqual(bob.blockedContacts.map(\.displayName), ["Alice"])
    XCTAssertEqual(bob.groupMemberName(alice.myID), "Alice", "a blocked member keeps their name")
    XCTAssertNil(bob.contacts.first { $0.id == alice.memberID })
    XCTAssertTrue(bob.messages(with: aliceOnBob).isEmpty)

    bob.unblockContact(id: alice.memberID)
    await bus.settle()
    XCTAssertFalse(bob.isBlocked(memberID: alice.memberID))
  }
}
