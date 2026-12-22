import CryptoKit
import PigeonFFI
import XCTest

@testable import Pigeon

// swiftlint:disable identifier_name
extension MessageRequestTests {
  func testScanningAnIncomingRequesterInPersonAcceptsTheRequest() async throws {
    let bus = TestBus()
    let keyA = SymmetricKey(size: .bits256)
    let keyB = SymmetricKey(size: .bits256)
    let a = try await launchFresh(
      seed: randomSeed(), key: keyA, file: "requests-rescan-a.store", bus: bus)
    let b = try await launchFresh(
      seed: randomSeed(), key: keyB, file: "requests-rescan-b.store", bus: bus)
    try await addRemoteCard(of: b, to: a, on: bus)
    let bOnA = try XCTUnwrap(a.contacts.first { $0.id == b.memberID })
    a.send("Hello from Alice", to: bOnA)
    await bus.settle()
    XCTAssertEqual(b.contacts.first { $0.id == a.memberID }?.requestState, .incoming)

    try await addCard(of: a, to: b, on: bus, admission: .verifiedInPerson)

    let aOnB = try XCTUnwrap(b.contacts.first { $0.id == a.memberID })
    XCTAssertEqual(aOnB.requestState, .none)
    XCTAssertTrue(b.canSendMessage(to: aOnB))
    b.send("Hi Alice", to: aOnB)
    await bus.settle()
    XCTAssertEqual(a.messages(with: bOnA).last { !$0.system }?.text, "Hi Alice")
    XCTAssertEqual(
      a.contacts.first { $0.id == b.memberID }?.requestState, ContactRequestState.none)
    a.send("Glad we met", to: bOnA)
    await bus.settle()
    XCTAssertEqual(b.messages(with: aOnB).last { !$0.system }?.text, "Glad we met")
  }

  func testRequestToSomeoneWhoScannedUsInPersonOpensTheChat() async throws {
    let bus = TestBus()
    let keyA = SymmetricKey(size: .bits256)
    let keyB = SymmetricKey(size: .bits256)
    let a = try await launchFresh(
      seed: randomSeed(), key: keyA, file: "requests-scanned-us-a.store", bus: bus)
    let b = try await launchFresh(
      seed: randomSeed(), key: keyB, file: "requests-scanned-us-b.store", bus: bus)
    try await addCard(of: a, to: b, on: bus, admission: .verifiedInPerson)
    try await addRemoteCard(of: b, to: a, on: bus)
    let bOnA = try XCTUnwrap(a.contacts.first { $0.id == b.memberID })

    a.send("Hello from Alice", to: bOnA)
    await bus.settle()

    let aOnB = try XCTUnwrap(b.contacts.first { $0.id == a.memberID })
    XCTAssertEqual(b.messages(with: aOnB).last { !$0.system }?.text, "Hello from Alice")
    b.send("Hi Alice", to: aOnB)
    await bus.settle()
    XCTAssertEqual(a.messages(with: bOnA).last { !$0.system }?.text, "Hi Alice")
    XCTAssertEqual(
      a.contacts.first { $0.id == b.memberID }?.requestState, ContactRequestState.none)
  }
}
// swiftlint:enable identifier_name
