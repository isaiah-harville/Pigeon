// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import CloudKit
import PigeonClientSDK
import XCTest

@testable import PigeonCloudHistory

/// One person's devices over an iCloud in memory.
final class CloudHistoryTests: XCTestCase {
  private let person = Person()

  func testTwoDevicesEndWithTheSameHistory() async throws {
    let phone = try person.device("phone")
    let bob = try phone.meet("Bob", of: person)
    try phone.send("from the phone", to: bob)
    var state = try await phone.sync()
    XCTAssertEqual(state, .current)

    let tablet = try person.device("tablet")
    state = try await tablet.sync()
    XCTAssertEqual(state, .current)
    XCTAssertEqual(try tablet.texts(with: bob), ["from the phone"])
    let card = try XCTUnwrap(try tablet.client.historyContacts().first?.card)
    _ = try tablet.client.addContact(card: card.base64EncodedString(), mutual: true)
    try tablet.send("from the tablet", to: bob)
    _ = try await tablet.sync()
    _ = try await phone.sync()
    XCTAssertEqual(try phone.texts(with: bob), ["from the phone", "from the tablet"])
    XCTAssertEqual(try tablet.texts(with: bob), try phone.texts(with: bob))
  }

  func testAKeyThatArrivesLateOpensWhatWaited() async throws {
    let tablet = try person.device("tablet")
    let phone = try person.device("phone")
    let bob = try phone.meet("Bob", of: person)
    try phone.send("hello", to: bob)
    _ = try await phone.sync()

    var state = try await tablet.sync()
    XCTAssertEqual(state, .waitingForKeys)
    XCTAssertEqual(tablet.keychain.held.count, 0, "it makes no key of its own")
    tablet.keychain.arrive()
    state = try await tablet.sync()
    XCTAssertEqual(state, .current)
    XCTAssertEqual(try tablet.texts(with: bob), ["hello"])
  }

  func testWithoutICloudKeychainADeviceKeepsOnlyItsOwnMessages() async throws {
    let phone = try person.device("phone")
    let bob = try phone.meet("Bob", of: person)
    try phone.send("old", to: bob)
    _ = try await phone.sync()

    let tablet = try person.device("tablet", syncsKeys: false)
    let carol = try tablet.meet("Carol", of: person)
    try tablet.send("new", to: carol)
    let state = try await tablet.sync()
    XCTAssertEqual(state, .waitingForKeys)
    XCTAssertEqual(try tablet.texts(with: carol), ["new"])
    XCTAssertEqual(try tablet.texts(with: bob), [])
  }

  func testEmptyingICloudKeepsWhatIsOnEachDevice() async throws {
    let phone = try person.device("phone")
    let bob = try phone.meet("Bob", of: person)
    try phone.send("old", to: bob)
    let key = try phone.client.createRecoveryKey()
    try phone.client.confirmRecoveryKey(typed: key)
    _ = try await phone.sync()
    let tablet = try person.device("tablet")
    _ = try await tablet.sync()

    try await phone.client.emptyHistoryStore()
    try phone.client.useHistory(option: .thisDevice)
    XCTAssertEqual(person.cloud.entries().count, 0)
    XCTAssertEqual(try phone.texts(with: bob), ["old"])
    let state = try await tablet.sync()
    XCTAssertEqual(state, .current)
    XCTAssertEqual(person.cloud.entries().count, 0, "the tablet does not bring it back")
    XCTAssertEqual(try tablet.texts(with: bob), ["old"])
  }

  func testEmptyingICloudAfterTheUserErasedItSucceeds() async throws {
    let phone = try person.device("phone")
    let bob = try phone.meet("Bob", of: person)
    try phone.send("old", to: bob)
    _ = try await phone.sync()
    person.cloud.eraseEverything()
    try await phone.client.emptyHistoryStore()
    XCTAssertEqual(person.cloud.entries().count, 0)
    XCTAssertEqual(try phone.texts(with: bob), ["old"])
  }

  func testADeletionReachesTheOtherDevice() async throws {
    let phone = try person.device("phone")
    let bob = try phone.meet("Bob", of: person)
    for text in ["keep", "delete"] { try phone.send(text, to: bob) }
    _ = try await phone.sync()
    let tablet = try person.device("tablet")
    _ = try await tablet.sync()

    try tablet.client.deleteHistoryMessage(message: try tablet.message(with: bob, at: 1))
    _ = try await tablet.sync()
    _ = try await phone.sync()
    XCTAssertEqual(try phone.texts(with: bob), ["keep"])
  }

  func testDeletingAllHistoryEmptiesICloudAndEveryDevice() async throws {
    let phone = try person.device("phone")
    let bob = try phone.meet("Bob", of: person)
    try phone.send("secret", to: bob)
    _ = try await phone.sync()
    let tablet = try person.device("tablet")
    _ = try await tablet.sync()
    let oldKeys = person.cloud.entries().compactMap { $0["key"] as? Data }

    try phone.client.deleteAllHistory()
    _ = try await phone.sync()
    tablet.keychain.arrive()
    _ = try await tablet.sync()
    XCTAssertEqual(try tablet.texts(with: bob), [])
    for entry in person.cloud.entries() {
      XCTAssertFalse(oldKeys.contains(try XCTUnwrap(entry["key"] as? Data)))
    }
  }

  func testTwoDevicesThatWriteTheSameEntriesAtOnceAgree() async throws {
    let phone = try person.device("phone")
    let bob = try phone.meet("Bob", of: person)
    for text in ["one", "two", "three"] { try phone.send(text, to: bob) }
    _ = try await phone.sync()
    let tablet = try person.device("tablet")
    _ = try await tablet.sync()
    let entries = person.cloud.entries().count

    for device in [phone, tablet] { try await device.client.restartHistoryStore() }
    async let first = phone.sync()
    async let second = tablet.sync()
    let states = try await [first, second]
    XCTAssertEqual(states, [.current, .current])
    XCTAssertEqual(person.cloud.entries().count, entries, "one record for each entry")
    let writes = person.cloud.with { $0.tick }
    for device in [phone, tablet] {
      let state = try await device.sync()
      XCTAssertEqual(state, .current)
      XCTAssertEqual(try device.texts(with: bob), ["one", "two", "three"])
    }
    XCTAssertEqual(person.cloud.with { $0.tick }, writes, "neither writes again")
  }

  func testAPartialFailureKeepsWhatWasRefusedForTheNextSync() async throws {
    let phone = try person.device("phone")
    let bob = try phone.meet("Bob", of: person)
    for text in ["one", "two", "three"] { try phone.send(text, to: bob) }
    let refused = Locked<CKRecord.ID?>(nil)
    person.cloud.with { state in
      state.refuses = { id in
        refused.with { first in
          first = first ?? id
          return first == id ? CKError(.networkFailure) : nil
        }
      }
    }
    var state = try await phone.sync()
    guard case .unavailable = state else { return XCTFail("\(state)") }
    person.cloud.with { $0.refuses = nil }
    state = try await phone.sync()
    XCTAssertEqual(state, .current)

    let tablet = try person.device("tablet")
    _ = try await tablet.sync()
    XCTAssertEqual(try tablet.texts(with: bob), ["one", "two", "three"])
  }

  func testAnotherAppleAccountGetsNothingUntilTheUserAgrees() async throws {
    let phone = try person.device("phone")
    let bob = try phone.meet("Bob", of: person)
    try phone.send("private", to: bob)
    _ = try await phone.sync()
    phone.database.set(\.user, FakeDatabase.second)
    for _ in 0..<2 {
      let state = try await phone.sync()
      XCTAssertEqual(state, .otherAccount)
    }
    XCTAssertTrue(person.cloud.records(of: FakeDatabase.second).isEmpty)

    let reopened = try phone.reopened(as: "phone", of: person)
    var state = try await reopened.sync()
    XCTAssertEqual(state, .otherAccount, "also after a launch")
    try await reopened.client.restartHistoryStore()
    state = try await reopened.sync()
    XCTAssertEqual(state, .current)
    XCTAssertFalse(person.cloud.entries(of: FakeDatabase.second).isEmpty)
  }

  func testASwitchInTheMiddleOfASyncWritesNothingToTheNewAccount() async throws {
    let phone = try person.device("phone")
    let bob = try phone.meet("Bob", of: person)
    try phone.send("private", to: bob)
    phone.database.set(\.switchesAfter, 1)
    var state = try await phone.sync()
    guard case .unavailable = state else { return XCTFail("\(state)") }
    XCTAssertTrue(person.cloud.records(of: FakeDatabase.second).isEmpty)
    state = try await phone.sync()
    XCTAssertEqual(state, .otherAccount)
  }

  func testHistoryDeletedInSettingsStaysDeletedUntilTheUserAgrees() async throws {
    let phone = try person.device("phone")
    let bob = try phone.meet("Bob", of: person)
    try phone.send("one", to: bob)
    _ = try await phone.sync()
    person.cloud.eraseEverything()
    try phone.send("two", to: bob)
    for _ in 0..<2 {
      let state = try await phone.sync()
      XCTAssertEqual(state, .erased)
    }
    XCTAssertTrue(person.cloud.records().isEmpty)
    XCTAssertEqual(try phone.texts(with: bob), ["one", "two"], "this device keeps its own")

    try await phone.client.restartHistoryStore()
    _ = try await phone.sync()
    let tablet = try person.device("tablet")
    _ = try await tablet.sync()
    XCTAssertEqual(try tablet.texts(with: bob), ["one", "two"])
  }

  func testAResetOfICloudKeychainSealsEverythingAgain() async throws {
    let phone = try person.device("phone")
    let bob = try phone.meet("Bob", of: person)
    try phone.send("old", to: bob)
    _ = try await phone.sync()
    phone.keychain.lose()
    _ = try await phone.sync()
    let tablet = try person.device("tablet")
    _ = try await tablet.sync()
    XCTAssertEqual(try tablet.texts(with: bob), ["old"])
  }

  func testALockedDeviceSyncsAfterItIsUnlocked() async throws {
    let phone = try person.device("phone")
    let bob = try phone.meet("Bob", of: person)
    try phone.send("one", to: bob)
    _ = try await phone.sync()
    phone.keychain.isLocked = true
    try phone.send("two", to: bob)
    var state = try await phone.sync()
    XCTAssertEqual(state, .locked)
    phone.keychain.isLocked = false
    state = try await phone.sync()
    XCTAssertEqual(state, .current)
  }

  func testICloudNeverSeesTextNamesIdsOrKeys() async throws {
    let phone = try person.device("phone", account: "sam@example.com")
    let bob = try phone.meet("Roberta Findable", of: person)
    let sentID = try phone.client.sendText(memberId: bob, text: "a findable secret")
    _ = try await phone.sync()

    let keys = phone.keychain.held.compactMap { $0[kSecValueData as String] as? Data }
    XCTAssertEqual(keys.count, 1)
    var secrets = [
      "a findable secret", "Roberta", "Findable", "sam@example.com", sentID, bob,
      phone.client.memberId(), "relay.invalid",
    ].flatMap { [Data($0.utf8), Data($0.lowercased().utf8)] }
    secrets += [bob, phone.client.memberId()].compactMap { Data(hex: $0) }
    secrets += keys.map { $0.suffix(32) }
    let seen = person.cloud.with { $0.seen }
    let keyID = try XCTUnwrap(person.cloud.entries().first?["key"] as? Data)
    XCTAssertTrue(seen.contains(keyID), "it would have been found")
    for bytes in seen {
      for secret in secrets { XCTAssertNil(bytes.range(of: secret)) }
    }
  }

  func testOnlyHistoryKeysAreSynced() async throws {
    let phone = try person.device("phone")
    let bob = try phone.meet("Bob", of: person)
    try phone.send("hello", to: bob)
    _ = try await phone.sync()
    try await phone.client.rotateHistoryKey()
    let items = phone.keychain.held
    XCTAssertEqual(items.count, 2)
    for item in items {
      XCTAssertEqual(item[kSecAttrSynchronizable as String] as? Bool, true)
      XCTAssertEqual(
        item[kSecAttrAccessible as String] as? String, kSecAttrAccessibleWhenUnlocked as String)
      let service = try XCTUnwrap(item[kSecAttrService as String] as? String)
      XCTAssertTrue(service.hasPrefix("app.pigeonwire.history-key."))
    }
  }

  func testTwoAppAccountsOnOneAppleAccountStayApart() async throws {
    let sam = try person.device("phone", account: "sam")
    let bob = try sam.meet("Bob", of: person)
    try sam.send("Sam's", to: bob)
    _ = try await sam.sync()
    let alex = try person.device("other", account: "alex")
    let state = try await alex.sync()
    XCTAssertEqual(state, .current)
    XCTAssertEqual(try alex.client.historyConversations(), [])
  }
}
