import Foundation
import PigeonClientSDK
import XCTest

@testable import Pigeon

/// What the user and the diagnostics see when the engine will not take or give
/// a message.
extension SessionEngineTests {
  func testAMessageTheEngineRefusesForGoodIsMarkedNotSentAtOnce() async throws {
    let fixture = try await makeFixture()
    let contact = try await addPeer("Bob", to: fixture)
    for refusal in [
      MessagingError.Unknown(message: ""), .Refused(message: ""), .Invalid(message: ""),
    ] {
      fixture.engine.refusal = refusal
      fixture.manager.send("refused", to: contact)
      XCTAssertEqual(fixture.manager.messages(with: contact).last?.delivery, .failed)
    }
  }

  func testAMessageTheEngineMayStillTakeKeepsWaiting() async throws {
    let fixture = try await makeFixture()
    let contact = try await addPeer("Bob", to: fixture)
    fixture.engine.refusal = .KeysUnavailable
    fixture.manager.send("later", to: contact)
    XCTAssertEqual(fixture.manager.messages(with: contact).last?.delivery, .sending)
  }

  func testAMessageFromSomeoneTheEngineDoesNotListLeavesADiagnostic() async throws {
    let fixture = try await makeFixture()
    let stranger = Contact(
      id: Data(repeating: 7, count: 48), card: nil, displayName: "", verifiedInPerson: false)
    fixture.state.events = [message("from nobody", from: stranger)]
    fixture.manager.absorbEngineEvents()
    XCTAssertTrue(fixture.state.events.isEmpty)
    XCTAssertTrue(fixture.manager.contacts.isEmpty)
    XCTAssertTrue(
      fixture.manager.log.contains(DiagnosticEvent.messageFromUnknownSender.message))
  }

  func testAMessageOverTheLimitIsNotSent() async throws {
    let fixture = try await makeFixture()
    let contact = try await addPeer("Bob", to: fixture)
    let longest = String(repeating: "a", count: MessageText.maximumBytes)
    fixture.manager.send(longest + "a", to: contact)
    XCTAssertTrue(fixture.manager.messages(with: contact).filter(\.mine).isEmpty)
    fixture.manager.send(longest + "  ", to: contact)
    XCTAssertEqual(fixture.manager.messages(with: contact).filter(\.mine).count, 1)
  }

  func testTheLimitCountsBytesAfterTrimming() {
    let longest = String(repeating: "é", count: MessageText.maximumBytes / 2)
    XCTAssertFalse(MessageText.isTooLong(" \(longest)\n"))
    XCTAssertTrue(MessageText.isTooLong(longest + "a"))
  }
}
