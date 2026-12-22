import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

final class GroupFrameCorpusTests: XCTestCase {
  private typealias Corpus = RelayFrameCorpus
  private let coordinationID = Data((0..<32).map(UInt8.init))
  private let capabilityID = Data(repeating: 0x06, count: 32)
  private let locator = Data(repeating: 0x2a, count: 32)
  private let publicKey = Data(repeating: 0x07, count: pigeonSigningPublicKeyBytes)
  private let signature = Data(repeating: 0x08, count: pigeonSignatureBytes)
  private let candidate = Data([5, 6])
  private let timestamp: UInt64 = 1_700_000_000

  private var capabilities: [PigeonGroupRelayCapability] {
    [
      PigeonGroupRelayCapability(
        capabilityID: capabilityID, publicKey: publicKey, canAppend: true, canRead: true,
        canControl: true)
    ]
  }

  private var receipt: GroupRelayProtocol.CoordinatorReceipt {
    GroupRelayProtocol.CoordinatorReceipt(
      coordinationID: coordinationID, sequence: 7,
      priorReceiptHash: Data(repeating: 0x33, count: 32), claimedBaseEpoch: 6,
      entryHash: Data(repeating: 0x44, count: 32), signature: signature)
  }

  private func corpus(_ name: String) throws -> NSDictionary {
    try Corpus.object("group-v9", name)
  }

  private func assertEncodes(
    _ frame: Data, as name: String, line: UInt = #line
  ) throws {
    XCTAssertEqual(try Corpus.object(encoded: frame), try corpus(name), name, line: line)
  }

  /// The app says `hello` in protocol 10, so it sends no protocol 9 hello.
  func testTheAppSendsAndReadsEveryGroupFrameButPushRegistrationAndTheProtocol9Hello() throws {
    let notSent: Set<String> = ["client-register_push", "client-unregister_push", "client-hello"]
    let covered: Set<String> = [
      "client-register", "client-register-admitted", "client-authenticate",
      "client-auth", "client-append", "client-fetch", "client-advance",
      "client-replace_capabilities", "client-revoke_group", "client-coordinator_key",
      "client-coordinator_submit", "client-coordinator_fetch", "client-deposit_welcome",
      "client-fetch_welcome", "server-compatible", "server-incompatible", "server-challenge",
      "server-registration_challenge", "server-registered", "server-replaced", "server-appended",
      "server-entries",
      "server-wake", "server-ok", "server-error", "server-coordinator_key",
      "server-coordinator_receipt", "server-coordinator_candidates", "server-welcome_deposited",
      "server-welcome_drop", "server-welcome_missing",
    ]
    XCTAssertEqual(try Corpus.names("group-v9"), covered.union(notSent))
  }

  func testConnectionFramesEncodeToTheCorpus() throws {
    let registration = PigeonGroupRelayRegistration(
      coordinationID: coordinationID, capabilities: capabilities, signature: signature,
      authorizationGeneration: 3, permanentControllerPublicKey: publicKey)
    try assertEncodes(GroupRelayProtocol.register(registration), as: "client-register")
    try assertEncodes(
      GroupRelayProtocol.register(
        registration, admissionSolution: Data(repeating: 0x05, count: 8)),
      as: "client-register-admitted")
    try assertEncodes(
      GroupRelayProtocol.authenticate(coordinationID: coordinationID, capabilityID: capabilityID),
      as: "client-authenticate")
    try assertEncodes(GroupRelayProtocol.auth(signature: signature), as: "client-auth")
    try assertEncodes(
      GroupRelayProtocol.action(
        .append(
          PigeonGroupRelayAppend(coordinationID: coordinationID, ciphertext: Corpus.ciphertext))),
      as: "client-append")
    try assertEncodes(GroupRelayProtocol.fetch(after: 41), as: "client-fetch")
    try assertEncodes(GroupRelayProtocol.advance(to: 42), as: "client-advance")
  }

  func testControlAndCoordinatorFramesEncodeToTheCorpus() throws {
    try assertEncodes(
      GroupRelayProtocol.action(
        .control(
          PigeonGroupRelayControl(
            coordinationID: coordinationID, kind: .replaceAll, publicKey: Data(),
            capabilities: capabilities, expectedGeneration: 3, newGeneration: 4,
            permanentControllerPublicKey: publicKey))),
      as: "client-replace_capabilities")
    try assertEncodes(
      GroupRelayProtocol.action(
        .control(
          PigeonGroupRelayControl(
            coordinationID: coordinationID, kind: .revokeAll, publicKey: Data(),
            capabilities: [], expectedGeneration: 4, newGeneration: 5,
            permanentControllerPublicKey: publicKey))),
      as: "client-revoke_group")
    try assertEncodes(GroupRelayProtocol.coordinatorKey(), as: "client-coordinator_key")
    try assertEncodes(
      GroupRelayProtocol.action(
        .coordinatorSubmission(
          PigeonGroupCoordinatorSubmission(
            coordinationID: coordinationID, claimedBaseEpoch: 6, candidate: candidate))),
      as: "client-coordinator_submit")
    try assertEncodes(
      GroupRelayProtocol.coordinatorFetch(after: 12), as: "client-coordinator_fetch")
    try assertEncodes(
      GroupRelayProtocol.action(
        .welcomeDeposit(
          PigeonGroupWelcomeDeposit(
            coordinationID: coordinationID, locator: locator, welcome: Corpus.ciphertext,
            readers: 13))),
      as: "client-deposit_welcome")
    try assertEncodes(GroupRelayProtocol.fetchWelcome(locator: locator), as: "client-fetch_welcome")
  }

  func testServerFramesDecodeFromTheCorpus() throws {
    let expected: [(String, GroupRelayProtocol.ServerFrame)] = [
      ("server-compatible", .compatible(protocolVersion: 9, relayVersion: "1.2.3")),
      ("server-incompatible", .incompatible(protocolVersion: 9, relayVersion: "1.2.3")),
      ("server-challenge", .challenge(Corpus.nonce)),
      (
        "server-registration_challenge",
        .registrationChallenge(nonce: Data(repeating: 0x0a, count: 32), difficulty: 18)
      ),
      ("server-registered", .registered),
      ("server-replaced", .replaced),
      ("server-appended", .appended(sequence: 42)),
      (
        "server-entries",
        .entries([.init(sequence: 42, ciphertext: Corpus.ciphertext, timestamp: timestamp)])
      ),
      ("server-wake", .wake),
      ("server-ok", .ok),
      ("server-error", .error("unauthorized")),
      ("server-coordinator_key", .coordinatorKey(publicKey)),
      ("server-coordinator_receipt", .coordinatorReceipt(receipt)),
      (
        "server-coordinator_candidates",
        .coordinatorCandidates([
          .init(receipt: receipt, candidate: candidate, timestamp: timestamp)
        ])
      ),
      ("server-welcome_deposited", .welcomeDeposited(locator: locator)),
      ("server-welcome_drop", .welcomeDrop(locator: locator, welcome: Corpus.ciphertext)),
      ("server-welcome_missing", .welcomeMissing(locator: locator)),
    ]
    for (name, frame) in expected {
      XCTAssertEqual(try GroupRelaySocket.decode(Corpus.data("group-v9", name)), frame, name)
    }
  }
}
