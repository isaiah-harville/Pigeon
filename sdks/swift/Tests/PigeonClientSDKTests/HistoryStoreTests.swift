// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import PigeonClientSDK
import XCTest

final class HistoryStoreTests: XCTestCase {
  private let home = URL.temporaryDirectory.appending(path: "pigeon-\(UUID().uuidString)")
  private let keys = EntryKeys()

  override func tearDown() {
    try? FileManager.default.removeItem(at: home)
  }

  private func client(_ name: String) throws -> MessagingClient {
    try MessagingClient.createWithHostKeys(
      config: HostKeysConfig(
        storageDir: home.appending(path: name).path(percentEncoded: false),
        vaultKey: Data(repeating: 7, count: 32), relayCaFile: nil),
      identity: nil, name: name, relays: ["wss://relay.invalid/ws"])
  }

  func testAnotherDeviceReadsWhatTheStoreHolds() async throws {
    let store = EntryStore()
    let phone = try client("phone")
    let tablet = try client("tablet")
    for device in [phone, tablet] { try device.useHistory(keys: keys, store: store) }
    let bob = try phone.addContact(card: try client("bob").cardQrPayload(), mutual: true).memberId
    _ = try phone.sendText(memberId: bob, text: "hello")

    let sent = try await phone.syncHistory()
    XCTAssertEqual(sent.state, .current)
    let got = try await tablet.syncHistory()
    XCTAssertEqual(got.state, .current)
    let messages = try tablet.historyMessages(
      conversation: .direct(person: .device(memberId: bob)), before: nil)
    let texts = messages.compactMap { message in
      if case .text(let text, _, _, _, _, _) = message.body { text } else { nil }
    }
    XCTAssertEqual(texts, ["hello"])
  }

  func testAStoreWithoutRecoveryCopiesSaysWhatItLacks() async throws {
    let phone = try client("phone")
    try phone.useHistory(backupIn: EntryStore())
    let key = try phone.createRecoveryKey()
    try phone.confirmRecoveryKey(typed: key)
    let sync = try await phone.syncHistory()
    guard case .unavailable(let message) = sync.state else {
      return XCTFail("\(sync.state)")
    }
    XCTAssertTrue(message.contains("recovery copies"))
    XCTAssertTrue(try phone.recoveryStatus().needsSync)
  }

  func testAnErrorOfTheStoreIsAState() async throws {
    let phone = try client("phone")
    try phone.useHistory(keys: keys, store: EntryStore(failure: .Full))
    let full = try await phone.syncHistory()
    XCTAssertEqual(full.state, .full)
  }

  func testClosingTheClientCancelsTheCall() async throws {
    let store = EntryStore(hangs: true)
    let phone = try client("phone")
    try phone.useHistory(keys: keys, store: store)
    let sync = Task { try await phone.syncHistory() }
    await fulfillment(of: [store.reached], timeout: 10)
    phone.close()
    await fulfillment(of: [store.cancelled], timeout: 10)
    _ = try? await sync.value
  }
}

private final class EntryKeys: HistoryKeyStore, @unchecked Sendable {
  private let lock = NSLock()
  private var keys: [Data: Data] = [:]

  func allKeys() throws -> [Data] { lock.withLock { Array(keys.values) } }
  func addKey(id: Data, key: Data) throws { lock.withLock { keys[id] = key } }
  func removeKey(id: Data) throws { lock.withLock { keys[id] = nil } }
}

/// Keeps what a client backs up, and nothing it can read.
actor BackupStore: HistoryStore {
  private let account: String
  private(set) var entries: [Data: HistoryEntry] = [:]
  private var media: [Data: Data] = [:]
  private var copies: [Data: RecoveryCopy] = [:]

  init(account: String) { self.account = account }

  func owner() async throws -> Data { Data(account.utf8) }
  func restore() async throws {}
  func put(entries new: [HistoryEntry]) async throws {
    for entry in new { entries[entry.name] = entry }
  }
  func remove(names: [Data]) async throws { for name in names { entries[name] = nil } }
  func changes(since _: Data?) async throws -> HistoryChanges {
    HistoryChanges(entries: Array(entries.values), cursor: Data(), more: false)
  }
  func putMedia(id: Data, sealed: Data) async throws { media[id] = sealed }
  func media(id: Data) async throws -> Data? { media[id] }
  func removeMedia(ids: [Data]) async throws { for id in ids { media[id] = nil } }
  func clear() async throws { (entries, media) = ([:], [:]) }
  func recoveryCopies() async throws -> [RecoveryCopy] { Array(copies.values) }
  func putRecoveryCopy(_ copy: RecoveryCopy) async throws { copies[copy.name] = copy }
  func removeRecoveryCopies(names: [Data]) async throws { for name in names { copies[name] = nil } }
}

private actor EntryStore: HistoryStore {
  nonisolated let reached = XCTestExpectation(description: "a call began")
  nonisolated let cancelled = XCTestExpectation(description: "the call was cancelled")
  private let failure: HistoryStoreError?
  private let hangs: Bool
  private var entries: [Data: HistoryEntry] = [:]
  private var media: [Data: Data] = [:]

  init(failure: HistoryStoreError? = nil, hangs: Bool = false) {
    self.failure = failure
    self.hangs = hangs
  }

  func owner() async throws -> Data {
    if hangs {
      reached.fulfill()
      do { try await Task.sleep(for: .seconds(60)) } catch { cancelled.fulfill() }
    }
    return Data("someone".utf8)
  }

  func restore() async throws {}

  func put(entries new: [HistoryEntry]) async throws {
    if let failure { throw failure }
    for entry in new { entries[entry.name] = entry }
  }

  func remove(names: [Data]) async throws { for name in names { entries[name] = nil } }

  func changes(since: Data?) async throws -> HistoryChanges {
    if let failure { throw failure }
    return HistoryChanges(entries: Array(entries.values), cursor: Data([1]), more: false)
  }

  func putMedia(id: Data, sealed: Data) async throws { media[id] = sealed }
  func media(id: Data) async throws -> Data? { media[id] }
  func removeMedia(ids: [Data]) async throws { for id in ids { media[id] = nil } }
  func clear() async throws { entries = [:] }
}
