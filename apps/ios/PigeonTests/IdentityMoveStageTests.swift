import CryptoKit
import Foundation
import XCTest

@testable import Pigeon

final class IdentityMoveStageTests: XCTestCase {
  func testAStagedMoveWithADamagedPayloadCanBeDiscarded() throws {
    let directory = FileManager.default.temporaryDirectory
      .appendingPathComponent("move-stage-\(UUID().uuidString)", isDirectory: true)
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: directory) }
    let markerURL = directory.appendingPathComponent("marker")
    let payloadURL = directory.appendingPathComponent("pigeon.identity-move.payload")
    let account = "identity.mls.mldsa65.seed"
    let scoped = KeychainStore(account: "identity-move.stage." + account)
    try scoped.set(randomSeed(), accessibility: .whenUnlocked)
    defer { try? scoped.delete() }
    let marker: [String: Any] = [
      "formatVersion": 2, "transferID": UUID().uuidString,
      "archiveDigest": Data(repeating: 1, count: 32), "scopedAccounts": [account],
      "activated": false,
    ]
    try PropertyListSerialization.data(fromPropertyList: marker, format: .binary, options: 0)
      .write(to: markerURL)
    try Data("damaged".utf8).write(to: payloadURL)
    let root = InMemoryKeyStore(seed: randomSeed())
    let vault = InMemoryKeyStore(seed: randomSeed())
    let stage = IdentityMoveStage(markerURL: markerURL, rootStore: root, vaultStore: vault)

    try stage.discardUnretired()

    XCTAssertFalse(stage.isPending)
    XCTAssertFalse(FileManager.default.fileExists(atPath: payloadURL.path))
    XCTAssertNil(try root.get())
    XCTAssertNil(try vault.get())
    XCTAssertNil(try scoped.get(), "no staged identity key stays behind")
  }
}
