import CryptoKit
import PigeonFFI
import XCTest

@testable import Pigeon

@MainActor
final class ContactsBookTests: XCTestCase {

  private func contact(_ manager: SessionManager, _ id: Data) -> Contact {
    manager.contacts.first { $0.id == id }!
  }

  private func establish(_ a: SessionManager, _ b: SessionManager) throws {
    b.addContact(try contactCard(a), admission: .verifiedInPerson)
    a.addContact(try contactCard(b), admission: .verifiedInPerson)
    XCTAssertTrue(a.canUseCorePairwise(with: contact(a, b.memberID)))
    XCTAssertTrue(b.canUseCorePairwise(with: contact(b, a.memberID)))
  }

  func testDeleteConversationKeepsContactAndSession() throws {
    let bus = TestBus()
    let (keyA, keyB) = (SymmetricKey(size: .bits256), SymmetricKey(size: .bits256))
    wipeStoreFamily(keyA, "cbookA.store")
    wipeStoreFamily(keyB, "cbookB.store")

    let a = try launchSession(seed: randomSeed(), key: keyA, file: "cbookA.store", bus: bus)
    let b = try launchSession(seed: randomSeed(), key: keyB, file: "cbookB.store", bus: bus)
    try establish(a, b)

    a.send("hi there", to: contact(a, b.memberID))
    XCTAssertTrue(b.messages(with: contact(b, a.memberID)).contains { $0.text == "hi there" })
    XCTAssertTrue(b.chatContacts.contains { $0.id == a.memberID })

    b.deleteConversation(with: contact(b, a.memberID))

    XCTAssertTrue(b.contacts.contains { $0.id == a.memberID }, "contact stays in the book")
    XCTAssertFalse(b.chatContacts.contains { $0.id == a.memberID }, "chat leaves the home list")
    XCTAssertTrue(b.messages(with: contact(b, a.memberID)).isEmpty, "history is cleared")
    XCTAssertTrue(b.canUseCorePairwise(with: contact(b, a.memberID)))

    b.startConversation(with: contact(b, a.memberID))
    XCTAssertTrue(b.chatContacts.contains { $0.id == a.memberID })
    b.send("back again", to: contact(b, a.memberID))
    XCTAssertTrue(a.messages(with: contact(a, b.memberID)).contains { $0.text == "back again" })
  }

  func testDeletedConversationStaysDeletedAfterRelaunch() throws {
    let bus = TestBus()
    let seedA = randomSeed()
    let (keyA, keyB) = (SymmetricKey(size: .bits256), SymmetricKey(size: .bits256))
    wipeStoreFamily(keyA, "cbookRA.store")
    wipeStoreFamily(keyB, "cbookRB.store")

    let a = try launchSession(seed: seedA, key: keyA, file: "cbookRA.store", bus: bus)
    let b = try launchSession(seed: randomSeed(), key: keyB, file: "cbookRB.store", bus: bus)
    try establish(a, b)
    b.send("yo", to: contact(b, a.memberID))
    let bID = b.memberID

    a.deleteConversation(with: contact(a, bID))
    XCTAssertFalse(a.chatContacts.contains { $0.id == bID })

    let relaunched = try launchSession(seed: seedA, key: keyA, file: "cbookRA.store", bus: bus)
    XCTAssertTrue(relaunched.contacts.contains { $0.id == bID }, "contact persists")
    XCTAssertFalse(
      relaunched.chatContacts.contains { $0.id == bID }, "deletion persists across relaunch")
  }

  func testRemoveContactForgetsEverything() throws {
    let bus = TestBus()
    let (keyA, keyB) = (SymmetricKey(size: .bits256), SymmetricKey(size: .bits256))
    wipeStoreFamily(keyA, "cbookXA.store")
    wipeStoreFamily(keyB, "cbookXB.store")

    let a = try launchSession(seed: randomSeed(), key: keyA, file: "cbookXA.store", bus: bus)
    let b = try launchSession(seed: randomSeed(), key: keyB, file: "cbookXB.store", bus: bus)
    try establish(a, b)
    let aID = a.memberID

    b.removeContact(contact(b, aID))

    XCTAssertFalse(b.contacts.contains { $0.id == aID }, "contact is gone from the book")
    XCTAssertFalse(b.chatContacts.contains { $0.id == aID })
    XCTAssertFalse(
      try XCTUnwrap(b.coreClient).stateSnapshot().pairwiseContacts.contains { $0.memberID == aID })
  }

  func testRemoteContactLinksEstablishAndPersistWithoutRescan() throws {
    let bus = TestBus()
    let seedA = randomSeed()
    let (keyA, keyB) = (SymmetricKey(size: .bits256), SymmetricKey(size: .bits256))
    wipeStoreFamily(keyA, "cbookLinkA.store")
    wipeStoreFamily(keyB, "cbookLinkB.store")

    let a = try launchSession(seed: seedA, key: keyA, file: "cbookLinkA.store", bus: bus)
    let b = try launchSession(seed: randomSeed(), key: keyB, file: "cbookLinkB.store", bus: bus)
    a.setMyName("Alice")
    b.setMyName("Bob")

    let aCard = try XCTUnwrap(
      a.myCard?.shareURL.flatMap { ContactCard(scanned: $0.absoluteString) })
    let bCard = try XCTUnwrap(
      b.myCard?.shareURL.flatMap { ContactCard(scanned: $0.absoluteString) })

    b.addContact(aCard, admission: .unverified)
    a.addContact(bCard, admission: .unverified)

    XCTAssertTrue(a.canUseCorePairwise(with: contact(a, b.memberID)))
    XCTAssertTrue(b.canUseCorePairwise(with: contact(b, a.memberID)))
    XCTAssertFalse(contact(a, b.memberID).verifiedInPerson)
    XCTAssertFalse(contact(b, a.memberID).verifiedInPerson)

    a.send("hello from afar", to: contact(a, b.memberID))
    XCTAssertTrue(
      b.messages(with: contact(b, a.memberID)).contains { $0.text == "hello from afar" })

    let relaunched = try launchSession(
      seed: seedA, key: keyA, file: "cbookLinkA.store", bus: bus)
    XCTAssertTrue(relaunched.canUseCorePairwise(with: contact(relaunched, b.memberID)))
    XCTAssertFalse(contact(relaunched, b.memberID).verifiedInPerson)
  }
}
