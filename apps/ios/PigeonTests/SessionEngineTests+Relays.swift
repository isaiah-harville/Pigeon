import Foundation
import PigeonClientSDK
import XCTest

@testable import Pigeon

/// Which relays the engine uses, and what the user is told about them.
extension SessionEngineTests {
  private func url(_ string: String) throws -> URL { try XCTUnwrap(URL(string: string)) }

  private func use(_ urls: [String]) throws {
    RelaySettings.setEntries(
      try urls.map { RelayEntry(url: try url($0), enabled: true) }
        + [RelayEntry(url: RelaySettings.recommendedURL, enabled: false)])
  }

  func testTurningConnectivityOffStopsTheEngineAndNothingStartsIt() async throws {
    let fixture = try await makeFixture()
    let contact = try await addPeer("Bob", to: fixture)
    XCTAssertTrue(fixture.engine.isStarted())

    fixture.manager.setConnectivityEnabled(false)
    fixture.manager.send("while off", to: contact)
    fixture.manager.setAppActive(true)
    await fixture.manager.refreshChats()
    await fixture.manager.connections?.settle()
    XCTAssertFalse(fixture.engine.isStarted())
    XCTAssertEqual(fixture.manager.relayLinkState, .disabled)

    fixture.manager.setConnectivityEnabled(true)
    await fixture.bus.settle()
    XCTAssertTrue(fixture.engine.isStarted())
    XCTAssertEqual(
      fixture.manager.messages(with: contact).last { $0.mine }?.delivery, .delivered,
      "the queued message goes out")
  }

  func testUnlockingWithConnectivityOffStartsNothing() async throws {
    ConnectivitySettings.setEnabled(false)
    let fixture = try await makeFixture()
    await fixture.manager.connections?.settle()
    XCTAssertFalse(fixture.engine.isStarted())
  }

  func testAnIncompatibleRelayIsNoLongerAdvertisedAndSaysWhatToDo() async throws {
    try use(["wss://kept.invalid/ws", "wss://old.invalid/ws"])
    let fixture = try await makeFixture()
    fixture.engine.states["wss://old.invalid/ws"] = .incompatible(
      minProtocol: 1, maxProtocol: 2)

    fixture.manager.handle(.connectionsChanged)
    await fixture.manager.connections?.settle()

    XCTAssertEqual(try fixture.engine.relays(), ["wss://kept.invalid/ws"])
    XCTAssertEqual(fixture.manager.relayURLs, [try url("wss://kept.invalid/ws")])
    let problem = fixture.manager.relayProblem(try url("wss://old.invalid/ws"))
    XCTAssertEqual(problem, .incompatible)
    XCTAssertNotNil(problem?.advice)

    let relaunched = try await fixture.relaunched()
    XCTAssertEqual(
      relaunched.incompatibleRelayURLs, [try url("wss://old.invalid/ws")],
      "a relaunch does not advertise it again before it answers")
  }

  func testARelayWithOnlyClassicalTLSSaysItsTLSMustBeUpdated() async throws {
    try use(["wss://classical.invalid/ws"])
    let fixture = try await makeFixture()
    fixture.engine.states["wss://classical.invalid/ws"] = .offline(
      reason: "the relay does not support post-quantum TLS (X25519MLKEM768)")

    fixture.manager.refreshConnections()

    XCTAssertEqual(
      fixture.manager.relayProblem(try url("wss://classical.invalid/ws")), .needsPostQuantumTLS)
    XCTAssertEqual(fixture.manager.relayLinkState, .failed)
  }

  func testARelaySavedWithAPasswordLosesItAndSaysSoUntilItConnects() async throws {
    try use(["wss://user:secret@mine.invalid/ws"])
    let fixture = try await makeFixture()
    let mine = try url("wss://mine.invalid/ws")
    XCTAssertEqual(RelaySettings.urls(), [mine])
    fixture.engine.states["wss://mine.invalid/ws"] = .offline(reason: "401")
    RelaySettings.signInRemoved = [mine]

    fixture.manager.refreshConnections()
    XCTAssertEqual(fixture.manager.relayProblem(mine), .signInRemoved)
    XCTAssertFalse(fixture.manager.log.contains { $0.contains("secret") })

    fixture.engine.states["wss://mine.invalid/ws"] = .online
    fixture.manager.refreshConnections()
    XCTAssertNil(fixture.manager.relayProblem(mine))
    XCTAssertTrue(RelaySettings.signInRemoved.isEmpty)
  }

  func testTwoEntriesThatDifferOnlyInTheirPasswordBecomeOne() throws {
    let plain = RelaySettings.withoutSignIns([
      RelayEntry(url: try url("wss://mine.invalid/ws"), enabled: false),
      RelayEntry(url: try url("wss://user:secret@mine.invalid/ws"), enabled: true),
    ])
    XCTAssertEqual(
      plain.entries, [RelayEntry(url: try url("wss://mine.invalid/ws"), enabled: true)])
    XCTAssertEqual(plain.removed, [try url("wss://mine.invalid/ws")])
  }

  func testAChatSaysWhatStopsItsMessages() async throws {
    try use(["wss://mine.invalid/ws"])
    let fixture = try await makeFixture()
    let reachable = try await addPeer("Bob", to: fixture)
    let unreachable = try await addPeer("Carol", to: fixture, relays: [])
    XCTAssertNil(fixture.manager.deliveryProblem(with: reachable))
    XCTAssertEqual(fixture.manager.deliveryProblem(with: unreachable), .contactHasNoRelay)
    fixture.manager.relayURLs = []
    XCTAssertEqual(fixture.manager.deliveryProblem(with: reachable), .noRelayOfMine)
    ConnectivitySettings.setEnabled(false)
    XCTAssertEqual(fixture.manager.deliveryProblem(with: reachable), .connectivityOff)
  }

  func testAPreferredRelayIsKeptAcrossARelaunch() async throws {
    let fixture = try await makeFixture()
    let relays = ["wss://one.invalid/ws", "wss://two.invalid/ws"]
    let contact = try await addPeer("Bob", to: fixture, relays: relays)
    fixture.manager.setPreferredRelay(try url(relays[1]), for: contact)
    let relaunched = try await fixture.relaunched()
    XCTAssertEqual(relaunched.contacts.first?.preferredRelayURL, try url(relays[1]))
  }
}
