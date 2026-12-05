import Foundation
import XCTest

@testable import Pigeon

@MainActor
final class PushRegistrationTests: XCTestCase {

  private let official = URL(string: "wss://relay.example.com/ws")!
  private let backup = URL(string: "wss://backup.example.com/ws")!
  private var suite = ""
  private var store: PushRegistrationStore!

  override func setUp() async throws {
    suite = "PushRegistrationTests-\(UUID().uuidString)"
    store = PushRegistrationStore(defaults: try XCTUnwrap(UserDefaults(suiteName: suite)))
  }

  override func tearDown() async throws {
    UserDefaults.standard.removePersistentDomain(forName: suite)
  }

  private func launchRelay() -> RelayTransport {
    let relay = RelayTransport(mailbox: nil, enabled: false, pushStore: store)
    relay.reconfigure([official, backup], draining: [])
    return relay
  }

  func testOptingOutWhileOfflineKeepsTheRemovalPendingAcrossRelaunch() {
    let relay = launchRelay()
    relay.setPushToken("aa11")
    relay.setPushToken(nil)

    let relaunched = launchRelay()

    XCTAssertNil(relaunched.pushToken)
    XCTAssertEqual(store.load().removals(pendingAt: official), ["aa11"])
    XCTAssertEqual(store.load().removals(pendingAt: backup), ["aa11"])
  }

  func testRotatingTheTokenAfterRelaunchRemovesThePriorToken() {
    launchRelay().setPushToken("aa11")

    let relaunched = launchRelay()
    XCTAssertEqual(relaunched.pushToken, "aa11")
    relaunched.setPushToken("bb22")

    XCTAssertEqual(store.load().removals(pendingAt: official), ["aa11"])
    XCTAssertEqual(store.load().current, "bb22")
  }

  func testOptingBackInWithTheSameTokenCancelsItsRemoval() {
    let relay = launchRelay()
    relay.setPushToken("aa11")
    relay.setPushToken(nil)
    relay.setPushToken("aa11")

    XCTAssertEqual(store.load().removals(pendingAt: official), [])
    XCTAssertEqual(store.load().current, "aa11")
  }

  func testARemovalStaysPendingUntilEveryRelayConfirmsIt() {
    var registrations = PushRegistrations()
    registrations.replace(current: "aa11", relays: [official, backup])
    registrations.replace(current: nil, relays: [official, backup])

    registrations.confirmRemoval(of: "aa11", at: official)
    XCTAssertEqual(registrations.removals(pendingAt: official), [])
    XCTAssertEqual(registrations.removals(pendingAt: backup), ["aa11"])

    registrations.confirmRemoval(of: "aa11", at: backup)
    XCTAssertTrue(registrations.pendingRemovals.isEmpty)
  }

  func testTheRelayConfirmsARemovalWithItsUnregisteredReply() {
    XCTAssertEqual(
      RelayTransport.classifyInbound(["type": "ok", "detail": "push unregistered"]),
      .pushUnregistered)
    XCTAssertEqual(
      RelayTransport.classifyInbound(["type": "ok", "detail": "push registered"]), .ignored)
  }
}
