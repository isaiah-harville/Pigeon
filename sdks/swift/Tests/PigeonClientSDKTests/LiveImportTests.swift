// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import PigeonClientSDK
import XCTest

/// Two people whose app state was written by the Pigeon app, moved onto the
/// SDK, chatting through a real relay. `scripts/e2e.sh --swift` starts it.
final class LiveImportTests: XCTestCase {
  func testTwoImportedAppsContinueTheirChat() async throws {
    let environment = ProcessInfo.processInfo.environment
    guard let relay = environment["PIGEON_SDK_RELAY_URL"],
      let relayCA = environment["PIGEON_SDK_RELAY_CA"]
    else {
      throw XCTSkip("set PIGEON_SDK_RELAY_URL and PIGEON_SDK_RELAY_CA; scripts/e2e.sh --swift does")
    }
    let home = try temporaryHome()
    defer { try? FileManager.default.removeItem(at: home) }
    let app = try AppFixture.load()
    func moved(_ person: AppFixture.Person) throws -> Host {
      let name = person.state.myName
      let vault = HostKeyedVault(
        storage: home.appendingPathComponent(name), vaultKey: Data(repeating: 9, count: 32),
        identity: person.identity, relayCA: relayCA)
      return Host(
        name: name,
        client: try vault.importApp(
          from: InMemoryCheckpoints(person.checkpointRecord), state: person.state(relays: [relay])))
    }
    let (alice, bob) = (try moved(app.alice), try moved(app.bob))
    let (aliceId, bobId) = (alice.memberId, bob.memberId)

    try await alice.goOnline()
    try await bob.goOnline()

    let waiting = app.waitingText
    try await bob.expect("the message Alice's app had queued") { body in
      guard case .message(let from, _, let text, let request, _, _, _, _) = body else {
        return false
      }
      return from.memberId == aliceId && text == waiting && !request
    }
    let reply = try bob.client.sendText(memberId: aliceId, text: "Still here")
    try await alice.expect("Bob's reply") { body in
      guard case .message(let from, let id, _, _, _, _, _, _) = body else { return false }
      return from.memberId == bobId && id == reply
    }
    try await bob.expect("Alice's delivery receipt") { body in
      if case .delivered(_, let id) = body { return id == reply }
      return false
    }
  }
}
