import CryptoKit
import XCTest

@testable import Pigeon

@MainActor
final class SessionSearchTests: XCTestCase {
  func testSearchFindsLiveMessagesAndSkipsDeletedOnes() throws {
    let bus = TestBus()
    let (keyA, keyB) = (SymmetricKey(size: .bits256), SymmetricKey(size: .bits256))
    wipeStoreFamily(keyA, "search-a.store")
    wipeStoreFamily(keyB, "search-b.store")
    let alice = try launchSession(seed: randomSeed(), key: keyA, file: "search-a.store", bus: bus)
    let bob = try launchSession(seed: randomSeed(), key: keyB, file: "search-b.store", bus: bus)
    alice.setMyName("Alice")
    bob.addContact(try contactCard(alice), admission: .verifiedInPerson)
    alice.addContact(try contactCard(bob), admission: .verifiedInPerson)
    let bobOnAlice = try XCTUnwrap(alice.contacts.first { $0.id == bob.memberID })
    alice.send("Lunch at noon?", to: bobOnAlice)
    alice.send("lunch is cancelled", to: bobOnAlice)
    let aliceOnBob = try XCTUnwrap(bob.contacts.first { $0.id == alice.memberID })
    let cancelled = try XCTUnwrap(
      bob.messages(with: aliceOnBob).first { $0.text.hasSuffix("cancelled") })
    bob.deleteForMe(cancelled, in: aliceOnBob)

    let results = bob.searchChats("LUNCH")

    XCTAssertEqual(results.hits.count, 1)
    XCTAssertEqual(results.hits.first?.conversation, .direct(alice.memberID))
    XCTAssertTrue(results.hits.first?.snippet.contains("Lunch at noon") == true)
  }
}
