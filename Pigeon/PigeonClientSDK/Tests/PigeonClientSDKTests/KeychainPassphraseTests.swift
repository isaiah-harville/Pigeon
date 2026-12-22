// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import PigeonClientSDK
import XCTest

final class KeychainPassphraseTests: XCTestCase {
  private let service = "app.pigeonwire.sdk-tests.\(UUID().uuidString)"
  private var storage: URL!

  override func setUpWithError() throws {
    storage = try temporaryHome().appendingPathComponent("vault")
  }

  override func tearDownWithError() throws {
    try? KeychainPassphrase.delete(service: service, account: "vault")
    try? FileManager.default.removeItem(at: storage.deletingLastPathComponent())
  }

  private func passphrase() throws -> String {
    try KeychainPassphrase.loadOrCreate(service: service, account: "vault", storage: storage)
  }

  func testThePassphraseIsMadeOnceAndReadBack() throws {
    let first = try passphrase()
    XCTAssertEqual(try passphrase(), first)
    XCTAssertEqual(Data(base64Encoded: first)?.count, 32)
    try KeychainPassphrase.delete(service: service, account: "vault")
    XCTAssertNotEqual(try passphrase(), first)
  }

  func testAVaultWhosePassphraseIsGoneIsNamedInsteadOfGettingANewOne() throws {
    let config = MessagingConfig(
      storageDir: storage.path, passphrase: try passphrase(), relayCaFile: nil)
    try MessagingClient.create(config: config, name: "Ada", relays: []).close()
    try KeychainPassphrase.delete(service: service, account: "vault")

    for _ in 0..<2 {
      XCTAssertThrowsError(try passphrase()) { error in
        XCTAssertEqual((error as? KeychainPassphrase.MissingForVault)?.storage, storage)
      }
    }
  }
}
