import CryptoKit
import XCTest

@testable import Pigeon

final class IdentityMoveArchiveTests: XCTestCase {
  func testArchiveKeepsAGroupsFormerRelaysAndOmitsSavedHistory() throws {
    let groupID = Data(repeating: 5, count: 32)
    var group = GroupConversation(id: groupID)
    group.messages = [
      GroupChatEntry(
        id: "old-message", sender: nil, mine: true,
        content: .message("old text", replyToMessageID: nil))
    ]
    group.rememberFormerRelay("wss://old.example/ws")
    var state = PersistedState()
    state.messagesMoved = true
    state.conversations["stray"] = [ChatMessage(mine: true, text: "old text")]
    state.groupConversations[groupID.base64EncodedString()] = PersistedGroup(group)
    state.myName = "Ada"

    let groupHex = String(repeating: "05", count: 32)
    let scopedSeeds = [
      "identity.mls.mldsa65.seed": Data(repeating: 8, count: 32),
      "identity.group.\(groupHex).capability.mldsa65.seed": Data(repeating: 7, count: 32),
      "identity.group.\(groupHex).recovery.mldsa65.seed": Data(repeating: 6, count: 32),
    ]
    let archive = try IdentityMoveArchive(
      transferID: UUID(), rootSeed: Data(repeating: 9, count: 32),
      scopedKeySeeds: scopedSeeds,
      engineState: Data("state".utf8), appState: state, relayURLs: [],
      disabledRelayURLs: [])
    let decoded = try IdentityMoveArchive.decode(archive.encode())

    XCTAssertEqual(decoded.formatVersion, 3)
    XCTAssertEqual(decoded.rootSeed, Data(repeating: 9, count: 32))
    XCTAssertEqual(decoded.scopedKeySeeds, scopedSeeds)
    XCTAssertEqual(decoded.appState.myName, "Ada")
    XCTAssertTrue(decoded.appState.conversations.isEmpty)
    XCTAssertFalse(decoded.appState.messagesMoved)
    let moved = try XCTUnwrap(
      decoded.appState.groupConversations[groupID.base64EncodedString()]?.group)
    XCTAssertTrue(moved.messages.isEmpty)
    XCTAssertEqual(moved.formerRelays?.urls, ["wss://old.example/ws"])
  }

  private let state = Data("state".utf8)

  private func archive(
    engineState: Data, scopedSeeds: [String: Data] = [:], relays: [String] = []
  ) throws -> IdentityMoveArchive {
    try IdentityMoveArchive(
      transferID: UUID(), rootSeed: Data(repeating: 9, count: 32), scopedKeySeeds: scopedSeeds,
      engineState: engineState, appState: PersistedState(), relayURLs: relays,
      disabledRelayURLs: [])
  }

  /// What a phone on `version` sends: `archive` with some fields replaced.
  private func archive(version: Int, changing fields: [String: Any], without: [String])
    throws -> Data
  {
    var stored = try XCTUnwrap(
      PropertyListSerialization.propertyList(
        from: archive(engineState: state, relays: ["wss://relay.example/ws"]).encode(),
        format: nil) as? [String: Any])
    stored["formatVersion"] = version
    stored.merge(fields) { _, new in new }
    for key in without { stored[key] = nil }
    return try PropertyListSerialization.data(
      fromPropertyList: stored, format: .binary, options: 0)
  }

  private func checkpoint(digestOf digested: Data) -> [String: Any] {
    let bytes = Data("checkpoint".utf8)
    return ["generation": 1, "bytes": bytes, "sha256": Data(SHA256.hash(data: digested))]
  }

  func testArchiveRejectsNoStateAndAnInvalidKeySlot() {
    XCTAssertThrowsError(try archive(engineState: Data()))
    for account in [
      "identity.ed25519.private", "identity.mls.ed25519.private",
      "identity.group.\(String(repeating: "05", count: 32)).capability.ed25519.private",
    ] {
      XCTAssertThrowsError(
        try archive(
          engineState: state, scopedSeeds: [account: Data(repeating: 8, count: 32)]), account)
    }
  }

  func testAClassicalVersionOneArchiveIsRefused() throws {
    let versionOne = try archive(
      version: 1, changing: ["checkpoint": checkpoint(digestOf: Data("checkpoint".utf8))],
      without: ["engineState"])
    XCTAssertThrowsError(try IdentityMoveArchive.decode(versionOne)) { error in
      XCTAssertEqual(error as? IdentityMoveArchiveError, .invalidArchive)
    }
  }

  func testAnArchiveFromAPhoneOnAnEarlierVersionIsAccepted() throws {
    let older = try archive(
      version: 2, changing: ["checkpoint": checkpoint(digestOf: Data("checkpoint".utf8))],
      without: ["engineState", "droppedRelays", "disabledRelayURLs"])

    let decoded = try IdentityMoveArchive.decode(older)

    XCTAssertEqual(decoded.checkpoint?.bytes, Data("checkpoint".utf8))
    XCTAssertEqual(decoded.relayURLs, ["wss://relay.example/ws"])
    XCTAssertNil(decoded.droppedRelays)
    XCTAssertNil(decoded.disabledRelayURLs)
  }

  func testAnEarlierArchiveWithAWrongDigestOrBothStatesIsRefused() throws {
    XCTAssertThrowsError(
      try IdentityMoveArchive.decode(archive(
        version: 2, changing: ["checkpoint": checkpoint(digestOf: Data("other".utf8))],
        without: ["engineState"])))
    XCTAssertThrowsError(
      try IdentityMoveArchive.decode(archive(
        version: 3, changing: ["checkpoint": checkpoint(digestOf: Data("checkpoint".utf8))],
        without: [])))
  }
}
