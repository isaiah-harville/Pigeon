import Foundation
import PigeonClientSDK
import XCTest

@testable import Pigeon

/// A connection shows a contact's relay this device's IP address, so the app
/// leaves once the relay has stored what it sent.
extension LiveRelayTests {
  func testAContactsRelaySeesTheConnectionCloseOnceItStoredAMessage() async throws {
    let bobsRelay = try secondRelayURL()
    guard let log = ProcessInfo.processInfo.environment["PIGEON_LIVE_SECOND_PROXY_LOG"] else {
      throw XCTSkip("PIGEON_LIVE_SECOND_PROXY_LOG is not set. Run scripts/live-relay-test.sh.")
    }
    let alice = try await launch("Alice")
    RelaySettings.setEntries([
      RelayEntry(url: bobsRelay, enabled: true),
      RelayEntry(url: RelaySettings.recommendedURL, enabled: false),
    ])
    let bob = try await launch("Bob")
    try await waitUntil("both mailboxes authenticated") {
      alice.relayLinkState == .online && bob.relayLinkState == .online
    }
    try await pair(requester: alice, accepter: bob)
    try await waitUntil("Bob's relay is left to Bob") { self.connections(in: log) == 1 }

    await setOnline(false, bob)
    try await waitUntil("nobody is connected") { self.connections(in: log) == 0 }
    let opened = try openings(in: log)
    let contact = try XCTUnwrap(alice.contacts.first { $0.id == bob.myMemberID })
    alice.send("while you are away", to: contact)
    try await waitUntil("Bob's relay stores the message") {
      self.sent(alice, to: bob).last?.delivery == .sent
    }
    XCTAssertGreaterThan(try openings(in: log), opened)
    try await waitUntil("Alice leaves again") { self.connections(in: log) == 0 }
  }

  /// The script's certificate does not name `[::1]`, so the system refuses it.
  func testARefusedCertificateIsNamedAsTheProblem() async throws {
    let refused = try XCTUnwrap(
      URL(string: relayURL.absoluteString.replacingOccurrences(of: "localhost", with: "[::1]")))
    do {
      _ = try await probeRelay(url: refused.absoluteString)
      XCTFail("the certificate names another host")
    } catch {
      XCTAssertEqual(RelayProblem(error), .untrustedCertificate)
    }

    RelaySettings.setEntries([
      RelayEntry(url: refused, enabled: true),
      RelayEntry(url: RelaySettings.recommendedURL, enabled: false),
    ])
    let alice = try await launch("Alice")
    try await waitUntil("the relay is refused for its certificate") {
      alice.relayStatuses.contains { status in
        guard case .offline(let reason) = status.state else { return false }
        return RelayProblem(engineReason: reason) == .untrustedCertificate
      }
    }
  }

  private func counts(in log: String) throws -> [Int] {
    try String(contentsOfFile: log, encoding: .utf8).split(separator: "\n").compactMap { line in
      line.wholeMatch(of: /relay connections: (\d+)/).flatMap { Int($0.1) }
    }
  }

  private func connections(in log: String) -> Int? { try? counts(in: log).last }

  private func openings(in log: String) throws -> Int {
    let counts = try counts(in: log)
    return zip([0] + counts, counts).count { $0 < $1 }
  }
}
