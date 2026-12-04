import CryptoKit
import Foundation
import PigeonFFI
import XCTest

@testable import Pigeon

@MainActor
final class MLSRelayIntegrationTests: XCTestCase {
  private final class ScopedStoreFactory: IdentityKeyStoreFactory {
    private var stores: [String: InMemoryKeyStore] = [:]

    func makeStore(account: String) -> any KeyStore {
      if let store = stores[account] { return store }
      let store = InMemoryKeyStore(seed: nil)
      stores[account] = store
      return store
    }
  }

  func testGroupRelayAuthorizationConfirmsForANewGroup() throws {
    let owner = try launch(seed: 74)
    defer { wipeStoreFamily(owner.store) }
    let coordinator = try MLDSA65.PrivateKey()
    try owner.manager.executeCore(
      PigeonCoreCommand(
        id: "create-solo-relay-group",
        body: .createGroup(
          PigeonCreateGroup(
            name: "Solo", memberIdentities: [],
            relayURL: "wss://relay.example/ws", meshEnabled: false,
            coordinatorPublicKey: coordinator.publicKey.rawRepresentation))))
    let group = try XCTUnwrap(owner.manager.groups.first)

    XCTAssertTrue(
      owner.manager.confirmGroupRelayAuthorization(
        groupID: group.groupID, capabilityID: group.capabilityID))
    XCTAssertTrue(
      owner.manager.confirmGroupRelayAuthorization(
        groupID: group.groupID, capabilityID: group.capabilityID),
      "confirming again is idempotent")
  }

  func testRelayReceiptForAnEffectWithTheLongestCommandIDIsApplied() throws {
    let owner = try launch(seed: 75)
    defer { wipeStoreFamily(owner.store) }
    let coordinator = try MLDSA65.PrivateKey()
    try owner.manager.executeCore(
      PigeonCoreCommand(
        id: "create-solo-group",
        body: .createGroup(
          PigeonCreateGroup(
            name: "Solo", memberIdentities: [],
            relayURL: "wss://relay.example/ws", meshEnabled: false,
            coordinatorPublicKey: coordinator.publicKey.rawRepresentation))))
    let group = try XCTUnwrap(owner.manager.groups.first)
    let longestCommandID =
      "rename:" + String(repeating: "a", count: SessionManager.maximumCoreCommandIDBytes - 7)
    try owner.manager.executeCore(
      PigeonCoreCommand(
        id: longestCommandID,
        body: .changeGroupPolicy(
          PigeonChangeGroupPolicy(
            groupID: group.groupID, kind: .nameChanged, subjectIdentity: Data(),
            stringValue: "Renamed", boolValue: false))))
    let item = try XCTUnwrap(
      try XCTUnwrap(owner.manager.coreClient).stateSnapshot().pendingOutbound.first {
        $0.kind == .groupCoordinator
      })
    guard case .coordinatorSubmission(let submission) = try item.relayAction() else {
      return XCTFail("Expected coordinator submission")
    }

    XCTAssertTrue(
      owner.manager.consumeCoordinatorCandidate(
        try signedReceipt(for: submission, key: coordinator), candidate: submission.candidate,
        requestID: "\(item.id):receipt"))
    XCTAssertEqual(owner.manager.groups.first?.name, "Renamed")
  }

  func testCoreCommandIDsStayWithinTheCoreLimit() {
    XCTAssertEqual(SessionManager.coreCommandID("ack-outbound", "item-1"), "ack-outbound:item-1")
    let key = String(repeating: "ab", count: 64) + ":" + String(repeating: "cd", count: 32)
    let long = SessionManager.coreCommandID("confirm-group-relay", key)
    XCTAssertLessThanOrEqual(long.utf8.count, SessionManager.maximumCoreCommandIDBytes)
    XCTAssertTrue(long.hasPrefix("confirm-group-relay:sha256-"))
    XCTAssertEqual(
      long, SessionManager.coreCommandID("confirm-group-relay", key),
      "the same key always maps to the same id")
  }

  func testRelayFramesDeliverEncryptedMLSMessageAfterGroupJoin() throws {
    let owner = try launch(seed: 71)
    let bob = try launch(seed: 72)
    let carol = try launch(seed: 73)
    defer {
      wipeStoreFamily(owner.store)
      wipeStoreFamily(bob.store)
      wipeStoreFamily(carol.store)
    }
    let relayURL = try XCTUnwrap(URL(string: "wss://relay.example/ws"))
    let coordinator = try MLDSA65.PrivateKey()
    for peer in [bob.manager, carol.manager] {
      try addContact(peer, to: owner.manager, relayURL: relayURL)
      try addContact(owner.manager, to: peer, relayURL: relayURL)
      try settle(owner.manager, peer)
    }

    let created = try owner.manager.executeCore(
      PigeonCoreCommand(
        id: "create-mls-relay-group",
        body: .createGroup(
          PigeonCreateGroup(
            name: "Birds", memberIdentities: [bob.manager.myID, carol.manager.myID],
            relayURL: relayURL.absoluteString, meshEnabled: false,
            coordinatorPublicKey: coordinator.publicKey.rawRepresentation))))
    XCTAssertEqual(created.outbound.filter { $0.kind == .pairwise }.count, 2)
    for peer in [bob.manager, carol.manager] {
      let request = try XCTUnwrap(
        created.outbound.first {
          $0.kind == .pairwise && $0.destination == peer.myMailboxAddress
        })
      try peer.executeCore(
        PigeonCoreCommand(
          id: "join-request-\(peer.myMailboxAddress?.hexEncoded ?? "")",
          body: .applyInbound(
            PigeonApplyInbound(
              kind: .pairwise, payload: request.payload,
              requestID: "join-request-\(peer.myMailboxAddress?.hexEncoded ?? "")"))))
      let material = try XCTUnwrap(
        try peer.coreClient?.stateSnapshot().pendingOutbound.first {
          $0.kind == .pairwise && $0.destination == owner.manager.myMailboxAddress
        })
      XCTAssertEqual(
        owner.manager.consumePairwiseMessage(
          material.payload, requestID: "join-material-\(peer.myMailboxAddress?.hexEncoded ?? "")"),
        .consumed)
    }

    let ownerSnapshot = try XCTUnwrap(owner.manager.coreClient).stateSnapshot()
    let submissionItem = try XCTUnwrap(
      ownerSnapshot.pendingOutbound.first {
        $0.kind == .groupCoordinator
      })
    guard case .coordinatorSubmission(let submission) = try submissionItem.relayAction() else {
      return XCTFail("Expected coordinator submission")
    }
    let receipt = try signedReceipt(for: submission, key: coordinator)
    XCTAssertTrue(
      owner.manager.consumeCoordinatorCandidate(
        receipt, candidate: submission.candidate, requestID: "initial-coordinator"))

    let dropItem = try XCTUnwrap(
      try XCTUnwrap(owner.manager.coreClient).stateSnapshot().pendingOutbound.first {
        $0.kind == .groupWelcomeDrop
      })
    guard case .welcomeDeposit(let deposit) = try dropItem.relayAction() else {
      return XCTFail("Expected a Welcome deposit")
    }
    XCTAssertEqual(deposit.readers, 2)
    XCTAssertTrue(owner.manager.acknowledgeCoreOutbound(dropItem.id))
    let welcomed = try XCTUnwrap(owner.manager.coreClient).stateSnapshot()
    for peer in [bob.manager, carol.manager] {
      let notice = try XCTUnwrap(
        welcomed.pendingOutbound.first {
          $0.kind == .pairwise && $0.destination == peer.myMailboxAddress
            && $0.id
              != created.outbound.first {
                $0.kind == .pairwise && $0.destination == peer.myMailboxAddress
              }?.id
        })
      XCTAssertLessThan(notice.payload.count, 16 * 1024)
      XCTAssertEqual(
        peer.consumePairwiseMessage(
          notice.payload, requestID: "notice-\(peer.myMailboxAddress?.hexEncoded ?? "")"),
        .consumed)
      let fetch = try XCTUnwrap(
        try peer.coreClient?.stateSnapshot().pendingOutbound.first {
          $0.kind == .groupWelcomeFetch
        })
      XCTAssertEqual(try fetch.welcomeFetch().locator, deposit.locator)
      XCTAssertTrue(peer.settleWelcomeFetch(fetch.id, welcome: deposit.welcome))
      XCTAssertTrue(
        peer.consumeCoordinatorCandidate(
          receipt, candidate: submission.candidate,
          requestID: "initial-coordinator-\(peer.myMailboxAddress?.hexEncoded ?? "")"))
    }

    let group = try XCTUnwrap(owner.manager.groups.first)
    let sent = try owner.manager.sendGroupMessage(
      "Hello over MLS relay", in: group, replyToMessageID: nil)
    let encrypted = try XCTUnwrap(sent.outbound.first { $0.kind == .groupMessage })
    guard case .append(let append) = try encrypted.relayAction() else {
      return XCTFail("Expected relay append")
    }
    let frame = try GroupRelayProtocol.action(.append(append))
    let object = try XCTUnwrap(JSONSerialization.jsonObject(with: frame) as? [String: String])
    XCTAssertEqual(object["type"], "append")
    let ciphertext = try XCTUnwrap(Data(base64Encoded: try XCTUnwrap(object["ciphertext"])))
    XCTAssertEqual(ciphertext, append.ciphertext)
    XCTAssertNil(ciphertext.range(of: Data("Hello over MLS relay".utf8)))

    XCTAssertEqual(
      bob.manager.consumeGroupRelayMessage(ciphertext, requestID: "relay-group-1"), .accepted)
    let received = try XCTUnwrap(
      bob.manager.groupConversations[group.groupID]?.messages.last {
        if case .message = $0.content { return true }
        return false
      })
    XCTAssertEqual(received.content, .message("Hello over MLS relay", replyToMessageID: nil))
    XCTAssertEqual(received.senderIdentity, owner.manager.myID)
    XCTAssertEqual(
      bob.manager.consumeGroupRelayMessage(ciphertext, requestID: "relay-group-1"), .accepted)
    XCTAssertEqual(
      bob.manager.groupConversations[group.groupID]?.messages.filter {
        if case .message = $0.content { return true }
        return false
      }.count, 1)
  }

  private func launch(seed: UInt8) throws -> (manager: SessionManager, store: EncryptedStore) {
    let identity = try IdentityManager(
      store: InMemoryKeyStore(seed: Data(repeating: seed, count: 32)))
    let manager = SessionManager(
      identity: identity,
      mesh: MeshService(
        transport: BusTransport(
          identity: identity.publicKey, bus: TestBus())))
    let scopedStores = ScopedStoreFactory()
    manager.makeCoreIdentityProvider = {
      CoreIdentityProvider(rootIdentity: $0, storeFactory: scopedStores)
    }
    let file = "mls-relay-integration-\(UUID().uuidString).store"
    let store = EncryptedStore(key: SymmetricKey(size: .bits256), fileName: file)
    try manager.attachStore(store)
    return (manager, store)
  }

  private func addContact(_ peer: SessionManager, to manager: SessionManager, relayURL: URL)
    throws
  {
    peer.relayURLs = [relayURL]
    let card = try XCTUnwrap(peer.myCard)
    XCTAssertTrue(manager.addContact(card, admission: .verifiedInPerson))
  }

  /// Carries pairwise envelopes both ways until neither side has any left, so
  /// the two-member chat the group invitation travels over exists.
  private func settle(_ first: SessionManager, _ second: SessionManager) throws {
    for _ in 0..<8 {
      var delivered = 0
      for (sender, recipient) in [(first, second), (second, first)] {
        let mailbox = try XCTUnwrap(recipient.myMailboxAddress)
        let items = try XCTUnwrap(sender.coreClient).stateSnapshot().pendingOutbound.filter {
          $0.kind == .pairwise && $0.destination == mailbox
        }
        for item in items {
          let requestID = "settle-\(Data(SHA256.hash(data: item.payload)).hexEncoded)"
          XCTAssertEqual(
            recipient.consumePairwiseMessage(item.payload, requestID: requestID), .consumed)
          XCTAssertTrue(sender.acknowledgeCoreOutbound(item.id))
        }
        delivered += items.count
      }
      if delivered == 0 { return }
    }
    XCTFail("envelopes kept flowing")
  }

  private func signedReceipt(
    for submission: PigeonGroupCoordinatorSubmission, key: MLDSA65.PrivateKey
  ) throws -> PigeonCoordinatorReceipt {
    let entryHash = Data(SHA256.hash(data: submission.candidate))
    var transcript = Data("pigeon.relay.coordinator.receipt.v1".utf8)
    transcript.append(submission.coordinationID)
    var sequence = UInt64(1).bigEndian
    withUnsafeBytes(of: &sequence) { transcript.append(contentsOf: $0) }
    transcript.append(Data(repeating: 0, count: 32))
    var epoch = submission.claimedBaseEpoch.bigEndian
    withUnsafeBytes(of: &epoch) { transcript.append(contentsOf: $0) }
    transcript.append(entryHash)
    return PigeonCoordinatorReceipt(
      coordinationID: submission.coordinationID, sequence: 1,
      priorReceiptHash: Data(repeating: 0, count: 32),
      claimedBaseEpoch: submission.claimedBaseEpoch, entryHash: entryHash,
      signature: try key.signature(for: transcript))
  }
}
