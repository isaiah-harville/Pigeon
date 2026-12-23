// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import CryptoKit
import Foundation
import PigeonClientSDK
import XCTest

/// People with several devices, from Swift and without a relay.
final class PersonTests: XCTestCase {
  private var home: URL!
  private var server: DirectoryServer!

  override func setUpWithError() throws {
    home = try temporaryHome()
    server = try DirectoryServer()
  }

  override func tearDownWithError() throws {
    try? FileManager.default.removeItem(at: home)
  }

  private func create(_ name: String) throws -> MessagingClient {
    let client = try MessagingClient.create(
      config: MessagingConfig(
        storageDir: home.appendingPathComponent(name).path, passphrase: "a passphrase",
        relayCaFile: nil),
      name: name, relays: ["wss://relay.invalid/ws"])
    try client.pinDirectory(directory: server.pinned)
    return client
  }

  private var bob: DirectoryAccount {
    DirectoryAccount(directory: DirectoryServer.name, account: "bob")
  }

  func testAListShowsThePersonAndWritingToThemNeedsThemAdded() async throws {
    let (ada, phone, tablet) = (try create("Ada"), try create("Phone"), try create("Tablet"))
    for device in [phone, tablet] { try await server.putCard(device.card(), account: "bob") }

    let person = try ada.applyDeviceList(signedList: await server.deviceList(of: "bob"))

    XCTAssertEqual(person.account, bob)
    XCTAssertEqual(person.personId, try bob.personId())
    XCTAssertEqual(person.devices.map(\.name), ["Phone", "Tablet"])
    XCTAssertEqual(person.devices.map(\.addedVersion), [1, 2])
    XCTAssertEqual(person.list?.version, 2)
    XCTAssertFalse(person.isVerified)
    XCTAssertEqual(try ada.person(personId: person.personId), person)

    XCTAssertThrowsError(try ada.sendText(memberId: person.personId, text: "too early")) { error in
      guard case MessagingError.Refused = error else { return XCTFail("\(error)") }
    }
    _ = try ada.addPerson(personId: person.personId)
    XCTAssertFalse(try ada.sendText(memberId: person.personId, text: "hello").isEmpty)
    try ada.blockPerson(personId: person.personId, name: "Bob")
    XCTAssertEqual(try ada.blocked().map(\.account), [bob])
    try ada.unblock(memberId: person.personId)
    XCTAssertFalse(try ada.isBlocked(memberId: person.personId))
  }

  func testARefusedListThrowsWhatTheAppMustDo() async throws {
    let (ada, phone, tablet) = (try create("Ada"), try create("Phone"), try create("Tablet"))
    try await server.putCard(phone.card(), account: "bob")
    let first = try await server.deviceList(of: "bob")
    try await server.putCard(tablet.card(), account: "bob")
    _ = try ada.applyDeviceList(signedList: await server.deviceList(of: "bob"))

    XCTAssertThrowsError(try ada.applyDeviceList(signedList: first)) { error in
      guard case MessagingError.Outdated = error else { return XCTFail("\(error)") }
    }
    let stranger = try DirectoryServer()
    try await stranger.putCard(phone.card(), account: "bob")
    let forged = try await stranger.deviceList(of: "bob")
    XCTAssertThrowsError(try ada.applyDeviceList(signedList: forged)) { error in
      guard case MessagingError.Untrusted = error else { return XCTFail("\(error)") }
    }
  }

  func testADeviceNamesItsAccountAndCanCallANewerOneNotMine() async throws {
    let (phone, unknown) = (try create("Phone"), try create("Unknown"))
    XCTAssertNil(try phone.account())
    try await signIn(phone, to: server, as: "bob")
    XCTAssertEqual(try phone.account(), bob)
    try await server.putCard(unknown.card(), account: "bob")
    _ = try phone.applyDeviceList(signedList: await server.deviceList(of: "bob"))

    try phone.rejectDevice(memberId: unknown.memberId())

    let devices = try XCTUnwrap(phone.person(personId: bob.personId())).devices
    XCTAssertEqual(devices.map(\.name), ["Phone", "Unknown"])
    XCTAssertEqual(devices.map(\.isRejected), [false, true])
  }

  func testADirectoryKeyHasTheIdThatAHeldGroupNames() throws {
    let key = server.key.publicKey.rawRepresentation
    XCTAssertEqual(try directoryKeyId(key: key).count, 64)
    XCTAssertThrowsError(try directoryKeyId(key: key.dropLast()))
  }
}
