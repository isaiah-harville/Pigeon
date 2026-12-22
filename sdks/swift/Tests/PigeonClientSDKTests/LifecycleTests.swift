// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import PigeonClientSDK
import XCTest

/// Starting, listening, closing, and opening again, without a relay.
final class LifecycleTests: XCTestCase {
  private var home: URL!

  override func setUpWithError() throws {
    home = try temporaryHome()
  }

  override func tearDownWithError() throws {
    try? FileManager.default.removeItem(at: home)
  }

  private var config: MessagingConfig {
    MessagingConfig(
      storageDir: home.appendingPathComponent("Ada").path, passphrase: "a passphrase",
      relayCaFile: nil)
  }

  func testClosingEndsEveryStreamAndTheDirectoryOpensAgainAtOnce() async throws {
    let ada = try MessagingClient.create(
      config: config, name: "Ada", relays: ["ws://127.0.0.1:1/ws"])
    try ada.start()
    let listeners = [ada.updates, ada.updates].map { updates in
      Task { () -> Int in
        var ready = 0
        for await update in updates where update == .eventsReady { ready += 1 }
        return ready
      }
    }
    try await Task.sleep(for: .milliseconds(100))

    ada.close()

    let reopened = try MessagingClient.open(config: config)
    XCTAssertEqual(reopened.memberId(), ada.memberId())
    for listener in listeners {
      let ready = await listener.value
      XCTAssertGreaterThanOrEqual(ready, 1, "each listener gets every update")
    }
    ada.close()
    XCTAssertThrowsError(try ada.contacts()) { error in
      XCTAssertEqual(error as? MessagingError, .Closed)
    }
    reopened.close()
  }

  func testACancelledListenerLetsTheClientGo() async throws {
    var ada: MessagingClient? = try MessagingClient.create(config: config, name: "Ada", relays: [])
    let updates = ada!.updates
    let listener = Task {
      for await _ in updates {}
    }
    try await Task.sleep(for: .milliseconds(100))
    listener.cancel()
    await listener.value
    weak let released = ada

    ada = nil

    XCTAssertNil(released)
    try MessagingClient.open(config: config).close()
  }

  func testTheVaultAndTheWakeDirectoryStayOutOfBackups() throws {
    let ada = try MessagingClient.create(config: config, name: "Ada", relays: [])
    defer { ada.close() }
    let wake = home.appendingPathComponent("wake")
    try ada.writeWakeSettings(dir: wake.path)
    for directory in [URL(fileURLWithPath: config.storageDir), wake] {
      let values = try directory.resourceValues(forKeys: [.isExcludedFromBackupKey])
      XCTAssertEqual(values.isExcludedFromBackup, true, directory.lastPathComponent)
    }
  }
}
