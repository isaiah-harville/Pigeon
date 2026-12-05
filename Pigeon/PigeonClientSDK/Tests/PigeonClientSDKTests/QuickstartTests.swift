// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import PigeonClientSDK
import XCTest

// The embedding guide (pigeon-client/docs/swift.md) shows the marked
// sections of this file.

// --8<-- [start:open]
func openMessaging(
  storage: URL, keychainService: String, name: String, relays: [String], relayCA: String?
) throws -> MessagingClient {
  let config = MessagingConfig(
    storageDir: storage.path,
    passphrase: try KeychainPassphrase.loadOrCreate(
      service: keychainService, account: storage.lastPathComponent),
    relayCaFile: relayCA)
  if messagingIdentityExists(storageDir: storage.path) {
    return try MessagingClient.open(config: config)
  }
  return try MessagingClient.create(config: config, name: name, relays: relays)
}
// --8<-- [end:open]

// --8<-- [start:events]
protocol EventStore: Sendable {
  func record(_ event: Event) throws
}

func deliverEvents(from client: MessagingClient, to store: some EventStore) async {
  drain(client, into: store)
  for await update in client.updates {
    switch update {
    case .eventsReady:
      drain(client, into: store)
    case .status(let line):
      print("relay: \(line)")
    }
  }
}

func drain(_ client: MessagingClient, into store: some EventStore) {
  do {
    try client.drainEvents(store.record)
  } catch {
    print("an event stays pending until the next drain: \(error)")
  }
}
// --8<-- [end:events]

final class MemoryStore: EventStore, @unchecked Sendable {
  private let lock = NSLock()
  private var events: [String: Event] = [:]

  func record(_ event: Event) {
    lock.lock()
    defer { lock.unlock() }
    events[event.id] = event
  }

  func contains(_ matches: (EventBody) -> Bool) -> Bool {
    lock.lock()
    defer { lock.unlock() }
    return events.values.contains { matches($0.body) }
  }
}

/// The Swift quickstart, run against a real relay. `scripts/e2e.sh --swift`
/// sets `PIGEON_SDK_RELAY_URL` and `PIGEON_SDK_RELAY_CA`; without them the
/// test is skipped.
final class QuickstartTests: XCTestCase {
  private static let keychainService = "app.pigeonwire.sdk-quickstart-test"

  func testTheQuickstartDeliversAMessageAndItsReceipt() async throws {
    let environment = ProcessInfo.processInfo.environment
    guard let relay = environment["PIGEON_SDK_RELAY_URL"],
      let relayCA = environment["PIGEON_SDK_RELAY_CA"]
    else {
      throw XCTSkip("set PIGEON_SDK_RELAY_URL and PIGEON_SDK_RELAY_CA; scripts/e2e.sh --swift does")
    }
    let home = try temporaryHome()
    let users = [
      try online("ada", "Ada", home: home, relay: relay, relayCA: relayCA),
      try online("bob", "Bob", home: home, relay: relay, relayCA: relayCA),
    ]
    defer {
      for user in users {
        user.listener.cancel()
        user.client.stop()
        try? KeychainPassphrase.delete(service: Self.keychainService, account: user.account)
      }
      try? FileManager.default.removeItem(at: home)
    }
    let (ada, adaEvents) = (users[0].client, users[0].events)
    let (bob, bobEvents) = (users[1].client, users[1].events)

    // --8<-- [start:send]
    let bobContact = try ada.addContact(card: bob.cardQrPayload(), mutual: true)
    _ = try bob.addContact(card: ada.cardQrPayload(), mutual: true)
    let messageId = try ada.sendText(memberId: bobContact.memberId, text: "hello, Bob")
    // --8<-- [end:send]

    try await waitUntil("Bob records Ada's message") {
      bobEvents.contains { body in
        guard case .message(let from, let id, let text, _, _) = body else { return false }
        return from.name == "Ada" && id == messageId && text == "hello, Bob"
      }
    }
    try await waitUntil("Ada records Bob's delivery receipt") {
      adaEvents.contains { body in
        guard case .delivered(_, let id) = body else { return false }
        return id == messageId
      }
    }
  }

  private struct Online {
    let account: String
    let client: MessagingClient
    let events: MemoryStore
    let listener: Task<Void, Never>
  }

  private func online(
    _ account: String, _ name: String, home: URL, relay: String, relayCA: String
  ) throws -> Online {
    let client = try openMessaging(
      storage: home.appendingPathComponent(account), keychainService: Self.keychainService,
      name: name, relays: [relay], relayCA: relayCA)
    try client.start()
    let events = MemoryStore()
    let listener = Task { await deliverEvents(from: client, to: events) }
    return Online(account: account, client: client, events: events, listener: listener)
  }

  private func waitUntil(_ what: String, _ condition: () -> Bool) async throws {
    let started = ContinuousClock.now
    while !condition() {
      guard started.duration(to: .now) < Host.deadline else {
        XCTFail("\(what) did not happen within \(Host.deadline)")
        return
      }
      try await Task.sleep(for: .milliseconds(20))
    }
  }
}
