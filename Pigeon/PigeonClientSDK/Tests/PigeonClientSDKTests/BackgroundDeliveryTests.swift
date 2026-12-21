// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import PigeonClientSDK
import UserNotifications
import XCTest

/// Background delivery without a relay: what `enable` and `disable` leave
/// behind, and the notification service's alert.
final class BackgroundDeliveryTests: XCTestCase {
  private var home: URL!
  private var delivery: BackgroundDelivery!

  override func setUpWithError() throws {
    home = try temporaryHome()
    delivery = BackgroundDelivery(
      directory: home.appendingPathComponent("wake", isDirectory: true),
      keychainService: "pigeon-sdk-tests-\(UUID().uuidString)", keychainAccessGroup: nil)
  }

  override func tearDownWithError() throws {
    try? delivery.disable(applyingTo: nil)
    try? FileManager.default.removeItem(at: home)
  }

  private func client() throws -> MessagingClient {
    try MessagingClient.create(
      config: MessagingConfig(
        storageDir: home.appendingPathComponent("Ada").path, passphrase: "a passphrase",
        relayCaFile: nil),
      name: "Ada", relays: ["ws://127.0.0.1:1/ws"])
  }

  func testDisableRemovesTheSeedAndTheWakeDirectory() async throws {
    let ada = try client()
    try ada.setPushToken(Data([0xa1, 0x0b]))
    try delivery.enable(for: ada)
    let settings = delivery.directory.appendingPathComponent("wake.json")
    XCTAssertTrue(FileManager.default.fileExists(atPath: settings.path))
    let drained = await delivery.drain(budget: .seconds(2))
    XCTAssertEqual(drained, WakeDrain(spooled: 0, unreachable: ["ws://127.0.0.1:1/ws"]))

    try delivery.disable(applyingTo: ada)

    XCTAssertFalse(FileManager.default.fileExists(atPath: delivery.directory.path))
    try delivery.enable(for: ada)
    try FileManager.default.removeItem(at: settings)
    let withoutSettings = await delivery.drain(budget: .seconds(2))
    XCTAssertNil(withoutSettings)
    try delivery.disable(applyingTo: ada)
    try ada.writeWakeSettings(dir: delivery.directory.path)
    let withoutSeed = await delivery.drain(budget: .seconds(2))
    XCTAssertNil(withoutSeed)
  }

  func testDisableAppliesWhatTheSpoolHoldsBeforeDeletingIt() throws {
    let ada = try client()
    try delivery.enable(for: ada)
    let entry = delivery.directory.appendingPathComponent("spool", isDirectory: true)
      .appendingPathComponent("000000000000001-\(String(repeating: "ab", count: 32)).envelope")
    try Data("not an envelope for Ada".utf8).write(to: entry)

    XCTAssertEqual(try delivery.disable(applyingTo: ada), SpoolDrain(applied: 1, kept: 0))

    XCTAssertFalse(FileManager.default.fileExists(atPath: delivery.directory.path))
    let siblings = try FileManager.default.contentsOfDirectory(atPath: home.path)
    XCTAssertEqual(siblings.filter { $0.contains("wake") }, [])
  }

  func testAnEmptySpoolAppliesNothing() throws {
    let ada = try client()
    try delivery.enable(for: ada)
    XCTAssertEqual(try delivery.receiveSpooled(into: ada), SpoolDrain(applied: 0, kept: 0))
    XCTAssertNil(try ada.nextEvent())
  }

  func testTheNotificationServiceShowsTheAppsAlertOnce() async throws {
    let service = AcmeNotificationService()
    let content = UNMutableNotificationContent()
    content.title = "New message"
    let request = UNNotificationRequest(identifier: "push", content: content, trigger: nil)
    let shown = expectation(description: "the alert")
    let titles = Titles()

    service.didReceive(request) { alert in
      titles.append(alert.title)
      shown.fulfill()
    }
    await fulfillment(of: [shown], timeout: 5)
    service.serviceExtensionTimeWillExpire()

    XCTAssertEqual(titles.all, ["Acme Chat"])
  }
}

private final class AcmeNotificationService: PigeonNotificationService {
  override func alert(_ content: UNMutableNotificationContent) -> UNNotificationContent {
    content.title = "Acme Chat"
    return content
  }
}

private final class Titles: @unchecked Sendable {
  private let lock = NSLock()
  private var titles: [String] = []

  func append(_ title: String) { lock.withLock { titles.append(title) } }
  var all: [String] { lock.withLock { titles } }
}

// --8<-- [start:extension]
final class NotificationService: PigeonNotificationService {
  override var delivery: BackgroundDelivery? { .acme }

  override func alert(_ content: UNMutableNotificationContent) -> UNNotificationContent {
    content.title = "Acme Chat"
    content.body = "You have a new message."
    return content
  }
}

extension BackgroundDelivery {
  static var acme: BackgroundDelivery? {
    FileManager.default
      .containerURL(forSecurityApplicationGroupIdentifier: "group.com.acme.chat")
      .map { container in
        BackgroundDelivery(
          directory: container.appendingPathComponent("pigeon-wake", isDirectory: true),
          keychainService: "com.acme.chat.pigeon",
          keychainAccessGroup: "ABCDE12345.com.acme.chat.shared")
      }
  }
}
// --8<-- [end:extension]
