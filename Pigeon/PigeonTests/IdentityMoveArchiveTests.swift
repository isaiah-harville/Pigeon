import CryptoKit
import XCTest

@testable import Pigeon

final class IdentityMoveArchiveTests: XCTestCase {
  func testArchiveKeepsGroupProjectionAndOmitsSavedHistory() throws {
    let groupID = Data(repeating: 5, count: 32)
    var group = GroupConversation(id: groupID)
    group.messages = [
      GroupChatEntry(
        id: "old-message", senderIdentity: nil, mine: true,
        content: .message("old text", replyToMessageID: nil), epoch: 1)
    ]
    group.markProcessed("old-message")
    var state = PersistedState()
    state.conversations["peer"] = []
    state.groupConversations[groupID.base64EncodedString()] = group
    state.myName = "Ada"
    let checkpointBytes = Data("checkpoint".utf8)
    let checkpoint = PersistedCoreCheckpoint(
      generation: 1, bytes: checkpointBytes,
      sha256: Data(SHA256.hash(data: checkpointBytes)))

    let groupHex = String(repeating: "05", count: 32)
    let scopedSeeds = [
      "identity.mls.mldsa65.seed": Data(repeating: 8, count: 32),
      "identity.group.\(groupHex).capability.mldsa65.seed": Data(repeating: 7, count: 32),
      "identity.group.\(groupHex).recovery.mldsa65.seed": Data(repeating: 6, count: 32),
    ]
    let archive = try IdentityMoveArchive(
      transferID: UUID(), rootSeed: Data(repeating: 9, count: 32),
      scopedKeySeeds: scopedSeeds,
      checkpoint: checkpoint, appState: state, relayURLs: [],
      disabledRelayURLs: [], droppedRelays: DroppedRelays())
    let decoded = try IdentityMoveArchive.decode(archive.encode())

    XCTAssertEqual(decoded.formatVersion, 2)
    XCTAssertEqual(decoded.rootSeed, Data(repeating: 9, count: 32))
    XCTAssertEqual(decoded.scopedKeySeeds, scopedSeeds)
    XCTAssertEqual(decoded.appState.myName, "Ada")
    XCTAssertTrue(decoded.appState.conversations.isEmpty)
    XCTAssertTrue(
      decoded.appState.groupConversations[groupID.base64EncodedString()]?.messages.isEmpty == true)
    XCTAssertTrue(
      decoded.appState.groupConversations[groupID.base64EncodedString()]?.hasProcessed(
        "old-message") == true)
  }

  func testArchiveRejectsWrongCheckpointDigestAndInvalidKeySlot() {
    let checkpoint = PersistedCoreCheckpoint(
      generation: 1, bytes: Data("checkpoint".utf8), sha256: Data(repeating: 0, count: 32))
    XCTAssertThrowsError(
      try IdentityMoveArchive(
        transferID: UUID(), rootSeed: Data(repeating: 9, count: 32),
        scopedKeySeeds: [:], checkpoint: checkpoint, appState: PersistedState(), relayURLs: [],
        disabledRelayURLs: [], droppedRelays: DroppedRelays()))
    let validBytes = Data("checkpoint".utf8)
    let validCheckpoint = PersistedCoreCheckpoint(
      generation: 1, bytes: validBytes, sha256: Data(SHA256.hash(data: validBytes)))
    XCTAssertThrowsError(
      try IdentityMoveArchive(
        transferID: UUID(), rootSeed: Data(repeating: 9, count: 32),
        scopedKeySeeds: ["identity.ed25519.private": Data(repeating: 8, count: 32)],
        checkpoint: validCheckpoint, appState: PersistedState(), relayURLs: [],
        disabledRelayURLs: [], droppedRelays: DroppedRelays()))
    for classical in [
      "identity.mls.ed25519.private",
      "identity.group.\(String(repeating: "05", count: 32)).capability.ed25519.private",
    ] {
      XCTAssertThrowsError(
        try IdentityMoveArchive(
          transferID: UUID(), rootSeed: Data(repeating: 9, count: 32),
          scopedKeySeeds: [classical: Data(repeating: 8, count: 32)],
          checkpoint: validCheckpoint, appState: PersistedState(), relayURLs: [],
          disabledRelayURLs: [], droppedRelays: DroppedRelays()),
        classical)
    }
  }

  func testAClassicalVersionOneArchiveIsRefused() throws {
    let bytes = Data("checkpoint".utf8)
    let archive = try IdentityMoveArchive(
      transferID: UUID(), rootSeed: Data(repeating: 9, count: 32), scopedKeySeeds: [:],
      checkpoint: PersistedCoreCheckpoint(
        generation: 1, bytes: bytes, sha256: Data(SHA256.hash(data: bytes))),
      appState: PersistedState(), relayURLs: [], disabledRelayURLs: [],
      droppedRelays: DroppedRelays())
    var fields = try XCTUnwrap(
      PropertyListSerialization.propertyList(from: archive.encode(), format: nil)
        as? [String: Any])
    fields["formatVersion"] = 1
    let versionOne = try PropertyListSerialization.data(
      fromPropertyList: fields, format: .binary, options: 0)

    XCTAssertThrowsError(try IdentityMoveArchive.decode(versionOne)) {
      XCTAssertEqual($0 as? IdentityMoveArchiveError, .invalidArchive)
    }
  }

  func testAnArchiveWithoutDroppedOrDisabledRelaysFromAnOlderBuildIsAccepted() throws {
    let bytes = Data("checkpoint".utf8)
    let archive = try IdentityMoveArchive(
      transferID: UUID(), rootSeed: Data(repeating: 9, count: 32), scopedKeySeeds: [:],
      checkpoint: PersistedCoreCheckpoint(
        generation: 1, bytes: bytes, sha256: Data(SHA256.hash(data: bytes))),
      appState: PersistedState(), relayURLs: ["wss://relay.example/ws"],
      disabledRelayURLs: [], droppedRelays: DroppedRelays())
    var fields = try XCTUnwrap(
      PropertyListSerialization.propertyList(from: archive.encode(), format: nil)
        as? [String: Any])
    XCTAssertNotNil(fields.removeValue(forKey: "droppedRelays"))
    XCTAssertNotNil(fields.removeValue(forKey: "disabledRelayURLs"))
    let older = try PropertyListSerialization.data(
      fromPropertyList: fields, format: .binary, options: 0)

    let decoded = try IdentityMoveArchive.decode(older)

    XCTAssertEqual(decoded.relayURLs, ["wss://relay.example/ws"])
    XCTAssertNil(decoded.droppedRelays)
    XCTAssertNil(decoded.disabledRelayURLs)
  }
}
