// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import PigeonClientSDK

@testable import PigeonCloudHistory

/// One person's iCloud, and the devices they use.
final class Person {
  let cloud = FakeCloud()
  let keychain = FakeICloudKeychain()
  let home = URL.temporaryDirectory.appending(path: "cloud-history-\(UUID().uuidString)")

  deinit { try? FileManager.default.removeItem(at: home) }

  func device(
    _ name: String, account: String = "sam", syncsKeys: Bool = true
  ) throws -> TestDevice {
    let phone = FakeSyncedKeychain(keychain)
    phone.isSynced = syncsKeys
    phone.arrive()
    return try TestDevice(
      client: makeClient(name, in: home), account: account, database: FakeDatabase(cloud),
      keychain: phone)
  }
}

final class TestDevice: Sendable {
  let client: MessagingClient
  let database: FakeDatabase
  let keychain: FakeSyncedKeychain
  let store: CloudHistoryStore
  let clock = TestClock()

  private let account: String

  init(
    client: MessagingClient, account: String, database: FakeDatabase, keychain: FakeSyncedKeychain
  ) throws {
    self.client = client
    self.account = account
    self.database = database
    self.keychain = keychain
    let clock = clock
    store = CloudHistoryStore(
      container: "iCloud.example", account: account, database: database, now: { clock.now })
    try client.useHistory(
      keys: CloudHistoryKeys(account: account, accessGroup: nil, keychain: keychain), store: store)
  }

  /// The same device after its app was closed and opened.
  func reopened(as name: String, of person: Person) throws -> TestDevice {
    client.close()
    return try TestDevice(
      client: openClient(name, in: person.home), account: account, database: database,
      keychain: keychain)
  }

  deinit { client.close() }

  func sync() async throws -> HistorySyncState {
    var done = try await client.syncHistory()
    while done.more { done = try await client.syncHistory() }
    return done.state
  }

  func texts(with contact: String) throws -> [String] {
    try client.historyMessages(conversation: .direct(person: .device(memberId: contact)))
      .compactMap {
        if case .text(let text, _, _, _, _, _) = $0.body { text } else { nil }
      }
  }

  func message(with contact: String, at index: Int) throws -> HistoryMessageRef {
    try client.historyMessages(conversation: .direct(person: .device(memberId: contact)))[index]
      .message
  }
}

final class TestClock: @unchecked Sendable {
  private let lock = NSLock()
  private var date = Date(timeIntervalSince1970: 1_800_000_000)
  var now: Date { lock.withLock { date } }
  func pass(_ seconds: TimeInterval) { lock.withLock { date += seconds } }
}

private func config(_ name: String, in home: URL) -> HostKeysConfig {
  HostKeysConfig(
    storageDir: home.appending(path: name).path(percentEncoded: false),
    vaultKey: Data(repeating: 7, count: 32), relayCaFile: nil)
}

func makeClient(_ name: String, in home: URL) throws -> MessagingClient {
  try MessagingClient.createWithHostKeys(
    config: config(name, in: home), identity: nil, name: name, relays: ["wss://relay.invalid/ws"])
}

func openClient(_ name: String, in home: URL) throws -> MessagingClient {
  try MessagingClient.openWithHostKeys(config: config(name, in: home), identity: nil)
}

final class Locked<Value>: @unchecked Sendable {
  private let lock = NSLock()
  private var value: Value
  init(_ value: Value) { self.value = value }
  func with<Answer>(_ body: (inout Value) -> Answer) -> Answer { lock.withLock { body(&value) } }
}

extension TestDevice {
  /// Adds someone to write to, and returns their member id.
  func meet(_ name: String, of person: Person) throws -> String {
    let other = try makeClient(name, in: person.home)
    defer { other.close() }
    return try client.addContact(card: try other.cardQrPayload(), mutual: true).memberId
  }

  func send(_ text: String, to contact: String) throws {
    _ = try client.sendText(memberId: contact, text: text)
  }
}
