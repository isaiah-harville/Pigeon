import CryptoKit
import Foundation
import XCTest

@testable import Pigeon

@MainActor
final class RelayURLTests: XCTestCase {
  private func archive(relayURLs: [String], disabled: [String] = []) throws -> IdentityMoveArchive {
    let bytes = Data("checkpoint".utf8)
    let archive = try IdentityMoveArchive(
      transferID: UUID(), rootSeed: Data(repeating: 9, count: 32), scopedKeySeeds: [:],
      checkpoint: PersistedCoreCheckpoint(
        generation: 1, bytes: bytes, sha256: Data(SHA256.hash(data: bytes))),
      appState: PersistedState(), relayURLs: relayURLs, disabledRelayURLs: disabled,
      droppedRelays: DroppedRelays())
    return try IdentityMoveArchive.decode(archive.encode())
  }

  func testOnlyWebSocketURLsWithAHostAndNoCredentialsAreRelays() {
    for valid in ["wss://relay.example/ws", "ws://relay.example/ws", " wss://relay.example "] {
      XCTAssertNotNil(RelayURL.parse(valid), valid)
    }
    let long = "wss://relay.example/" + String(repeating: "a", count: RelayURL.maximumBytes)
    for invalid in [
      "https://relay.example", "wss://", "garbage", "wss://user:secret@relay.example/ws", long,
    ] {
      XCTAssertNil(RelayURL.parse(invalid), String(invalid.prefix(40)))
      XCTAssertEqual(RelaySettings.sanitizeSharedRelayURLs([invalid]), [])
    }
  }

  func testAMoveCarriesEveryRelayTheUserAlreadyHas() throws {
    let many = (1...10).map { "wss://relay\($0).example/ws" }
    XCTAssertEqual(try archive(relayURLs: many).relayURLs, many)

    let moved = try archive(
      relayURLs: ["wss://user:secret@mine.example/ws"], disabled: ["wss://u@off.example/ws"])
    XCTAssertEqual(moved.relayURLs, ["wss://mine.example/ws"])
    XCTAssertEqual(moved.disabledRelayURLs, ["wss://off.example/ws"])
  }
}
