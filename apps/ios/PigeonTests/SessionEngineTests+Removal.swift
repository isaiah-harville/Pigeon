import Foundation
import PigeonClientSDK
import XCTest

@testable import Pigeon

/// Forgetting someone takes the engine's half first, then history's.
extension SessionEngineTests {
  private static let powerCut = CocoaError(.fileWriteUnknown)

  func testAContactTheEngineKeepsStaysInTheAppWithTheirChat() async throws {
    let fixture = try await makeFixture()
    let contact = try await addPeer("Bob", to: fixture)
    fixture.manager.send("hello", to: contact)
    fixture.engine.refusal = .Storage(message: "")

    XCTAssertFalse(fixture.manager.removeContact(contact))

    XCTAssertNotNil(fixture.state.contacts[contact.id.hexEncoded])
    let relaunched = try await fixture.relaunched()
    XCTAssertEqual(relaunched.contacts.map(\.id), [contact.id])
    XCTAssertTrue(texts(relaunched, contact).contains("hello"))
    XCTAssertTrue(relaunched.removeContact(contact))
    XCTAssertTrue(relaunched.contacts.isEmpty)
    XCTAssertNil(fixture.state.contacts[contact.id.hexEncoded])
  }

  func testRemovingAgainFinishesARemovalCutShortAfterTheEnginesHalf() async throws {
    var failing = false
    let fixture = try makeLocked(
      io: EncryptedStoreIO(
        write: { data, url, options in
          if failing { throw Self.powerCut }
          try data.write(to: url, options: options)
        }, remove: { try FileManager.default.removeItem(at: $0) }))
    try await fixture.manager.attachStore(fixture.store)
    await fixture.bus.settle()
    let contact = try await addPeer("Bob", to: fixture)
    failing = true
    XCTAssertFalse(fixture.manager.removeContact(contact))
    XCTAssertNil(fixture.state.contacts[contact.id.hexEncoded])
    failing = false

    let relaunched = try await fixture.relaunched()
    XCTAssertEqual(relaunched.contacts.map(\.id), [contact.id])
    XCTAssertTrue(relaunched.removeContact(contact))
    XCTAssertTrue(relaunched.contacts.isEmpty)
    let again = try await fixture.relaunched()
    XCTAssertTrue(again.contacts.isEmpty)
  }

  func testAnExpiredRequestTheEngineKeepsStaysUntilTheEngineLetsItGo() async throws {
    let fixture = try await makeFixture()
    let id = try addExpiredRequest(to: fixture)
    fixture.engine.refusal = .Storage(message: "")
    XCTAssertTrue(fixture.manager.purgeExpiredIncomingRequests(now: Date()))
    XCTAssertEqual(fixture.manager.contacts.map(\.id), [id])
    XCTAssertNotNil(fixture.state.contacts[id.hexEncoded])

    XCTAssertTrue(fixture.manager.purgeExpiredIncomingRequests(now: Date()))
    XCTAssertTrue(fixture.manager.contacts.isEmpty)
    XCTAssertNil(fixture.state.contacts[id.hexEncoded])
  }

  func testAnExpiredRequestTheEngineAlreadyForgotLeavesTheApp() async throws {
    let fixture = try await makeFixture()
    let id = try addExpiredRequest(to: fixture)
    fixture.state.contacts[id.hexEncoded] = nil
    XCTAssertTrue(fixture.manager.purgeExpiredIncomingRequests(now: Date()))
    XCTAssertTrue(fixture.manager.contacts.isEmpty)
  }

  private func addExpiredRequest(to fixture: Fixture) throws -> Data {
    let id = Data(repeating: 9, count: 48)
    fixture.state.contacts[id.hexEncoded] = .fake(
      ContactRef(memberId: id.hexEncoded, name: "Eve"), relays: [], .incomingRequest)
    var contact = Contact(id: id, card: nil, displayName: "Eve", verifiedInPerson: false)
    contact.requestState = .incoming
    contact.introductionReceived = true
    contact.requestCreatedAt = Date(timeIntervalSinceNow: -30 * 24 * 3600)
    fixture.manager.contacts.append(contact)
    return id
  }
}
