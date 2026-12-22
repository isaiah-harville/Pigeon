// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import PigeonClientSDK
import XCTest

/// Moving a client whose keys the app holds to another device, over the
/// harness relay. Skipped without it, as `LiveRelayTests` is.
final class LiveMoveTests: XCTestCase {
  func testAMovedClientGoesOnInItsChats() async throws {
    let environment = ProcessInfo.processInfo.environment
    guard let relay = environment["PIGEON_SDK_RELAY_URL"],
      let relayCA = environment["PIGEON_SDK_RELAY_CA"]
    else {
      throw XCTSkip("set PIGEON_SDK_RELAY_URL and PIGEON_SDK_RELAY_CA; scripts/e2e.sh --swift does")
    }
    let probe = try await probeRelay(url: relay, relayCaFile: relayCA)
    XCTAssertEqual(probe.protocol, 6)

    let home = try temporaryHome()
    defer { try? FileManager.default.removeItem(at: home) }
    let identity = SeededIdentity(seeds: [
      "identity.root.mldsa65.seed": Self.randomSeed(),
      "identity.mls.mldsa65.seed": Self.randomSeed(),
    ])
    let vault = { (name: String) in
      HostKeyedVault(
        storage: home.appendingPathComponent(name), vaultKey: Data(repeating: 5, count: 32),
        identity: identity, relayCA: relayCA)
    }
    let old = Host(name: "Ada", client: try vault("old").create(name: "Ada", relays: [relay]))
    let bob = try Host(name: "Bob", home: home, relays: [relay], relayCA: relayCA)
    _ = try old.client.addContact(card: bob.client.cardQrPayload(), mutual: true)
    _ = try bob.client.addContact(card: old.client.cardQrPayload(), mutual: true)
    try await old.goOnline()
    try await bob.goOnline()
    _ = try old.client.sendText(memberId: bob.memberId, text: "from the old phone")
    try await bob.expect("Ada's first message") { Self.isText($0, "from the old phone") }

    let state = try old.client.exportState()
    XCTAssertThrowsError(try old.client.start()) { error in
      guard case MessagingError.Exported = error else { return XCTFail("\(error)") }
    }
    let new = Host(name: "Ada", client: try vault("new").importState(state))
    try await new.goOnline()
    let states = try new.client.relayStates()
    XCTAssertEqual(states, [RelayStatus(url: relay, state: .online, dropped: false)])
    _ = try new.client.sendText(memberId: bob.memberId, text: "from the new phone")
    try await bob.expect("Ada's next message") { Self.isText($0, "from the new phone") }
  }

  private static func randomSeed() -> Data {
    Data((0..<32).map { _ in UInt8.random(in: .min ... .max) })
  }

  private static func isText(_ body: EventBody, _ expected: String) -> Bool {
    guard case .message(_, _, let text, _, _, _, _, _) = body else { return false }
    return text == expected
  }
}
