// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import PigeonClientSDK
import XCTest

final class LiveGroupUpgradeTests: XCTestCase {
  func testAGroupIsReplacedOnceEveryAppReadsLinkedDevices() async throws {
    let environment = ProcessInfo.processInfo.environment
    guard let relay = environment["PIGEON_SDK_RELAY_URL"],
      let relayCA = environment["PIGEON_SDK_RELAY_CA"]
    else {
      throw XCTSkip("set PIGEON_SDK_RELAY_URL and PIGEON_SDK_RELAY_CA; scripts/e2e.sh --swift does")
    }
    let home = try temporaryHome()
    defer { try? FileManager.default.removeItem(at: home) }
    let ada = try Host(name: "Ada", home: home, relays: [relay], relayCA: relayCA)
    let bob = try Host(name: "Bob", home: home, relays: [relay], relayCA: relayCA)
    for host in [ada, bob] { try await host.goOnline() }
    _ = try ada.client.addContact(card: bob.client.cardQrPayload(), mutual: true)
    _ = try bob.client.addContact(card: ada.client.cardQrPayload(), mutual: true)
    _ = try ada.client.sendText(memberId: bob.memberId, text: "hi")
    try await bob.expect("hi") {
      guard case .message = $0 else { return false }
      return true
    }
    try await ada.client.createGroup(name: "Birds", memberIds: [bob.memberId], relayUrl: relay)
    for host in [ada, bob] {
      try await host.expect("the group") {
        guard case .groupCreated = $0 else { return false }
        return true
      }
    }
    let old = try XCTUnwrap(ada.client.groups().first).groupId
    XCTAssertEqual(try ada.client.groupUpgrade(groupId: old).step, .notAllowed)

    for host in [ada, bob] { try host.client.readLinkedDevices() }
    XCTAssertEqual(try ada.client.groupUpgrade(groupId: old).waitingFor, [bob.memberId])
    try await ada.client.upgradeGroup(groupId: old)
    XCTAssertEqual(try upgradeLine(for: old, on: ada.client), "Waiting for the app of Bob")
    try ada.client.cancelGroupUpgrade(groupId: old)
    XCTAssertEqual(try ada.client.groupUpgrade(groupId: old).step, .ready)
    try await ada.client.upgradeGroup(groupId: old)
    _ = try bob.client.sendGroupText(groupId: old, text: "still here")

    for host in [ada, bob] {
      try await host.waitUntil("the new group") {
        _ = try ada.recordedCount { _ in false }
        _ = try bob.recordedCount { _ in false }
        return try host.client.groups().count == 2
      }
      XCTAssertEqual(
        try upgradeLine(for: old, on: host.client), "A new group took the place of this one.")
      let new = try XCTUnwrap(host.client.groupUpgrade(groupId: old).otherGroup)
      XCTAssertEqual(try host.client.groupUpgrade(groupId: new).otherGroup, old)
      XCTAssertEqual(try host.client.group(groupId: new).persons.count, 2)
      XCTAssertThrowsError(try host.client.sendGroupText(groupId: old, text: "too late"))
    }
  }
}
