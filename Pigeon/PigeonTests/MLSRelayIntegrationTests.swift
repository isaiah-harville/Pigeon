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
    let coordinator = try TestCoordinator()
    try owner.manager.executeCore(
      PigeonCoreCommand(
        id: "create-solo-relay-group",
        body: .createGroup(
          PigeonCreateGroup(
            name: "Solo", memberIdentities: [],
            relayURL: "wss://relay.example/ws", meshEnabled: false,
            coordinatorPublicKey: coordinator.publicKey))))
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
    let coordinator = try TestCoordinator()
    try owner.manager.executeCore(
      PigeonCoreCommand(
        id: "create-solo-group",
        body: .createGroup(
          PigeonCreateGroup(
            name: "Solo", memberIdentities: [],
            relayURL: "wss://relay.example/ws", meshEnabled: false,
            coordinatorPublicKey: coordinator.publicKey))))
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
        try coordinator.order(submission).publicValue, candidate: submission.candidate,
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
    let coordinator = try TestCoordinator()
    try formGroup(
      owner: owner.manager, members: [bob.manager, carol.manager], coordinator: coordinator)

    let group = try XCTUnwrap(owner.manager.groups.first)
    let sent = try owner.manager.sendGroupMessage(
      "Hello over MLS relay", in: group, replyToMessageID: nil, linkPreview: nil)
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

  func launch(seed: UInt8) throws -> (manager: SessionManager, store: EncryptedStore) {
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

  func addContact(_ peer: SessionManager, to manager: SessionManager, relayURL: URL)
    throws
  {
    peer.relayURLs = [relayURL]
    let card = try XCTUnwrap(peer.myCard)
    XCTAssertTrue(manager.addContact(card, admission: .verifiedInPerson))
  }

  /// Carries pairwise envelopes both ways until neither side has any left, so
  /// the two-member chat the group invitation travels over exists.
  func settle(_ first: SessionManager, _ second: SessionManager) throws {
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

  /// `owner` pairs with each of `members` and creates a relay group of them
  /// all, ordered by `coordinator`. Each member joins through the Welcome
  /// drop and applies the creation's receipt, as the relay would carry it.
  @discardableResult
  func formGroup(
    owner: SessionManager, members: [SessionManager], coordinator: TestCoordinator
  ) throws -> PigeonGroupState {
    let relayURL = try XCTUnwrap(URL(string: "wss://relay.example/ws"))
    for peer in members {
      try addContact(peer, to: owner, relayURL: relayURL)
      try addContact(owner, to: peer, relayURL: relayURL)
      try settle(owner, peer)
    }

    let created = try owner.executeCore(
      PigeonCoreCommand(
        id: "create-mls-relay-group",
        body: .createGroup(
          PigeonCreateGroup(
            name: "Birds", memberIdentities: members.map(\.myID),
            relayURL: relayURL.absoluteString, meshEnabled: false,
            coordinatorPublicKey: coordinator.publicKey))))
    let (receipt, submission) = try admit(
      members, to: owner, invited: created, through: coordinator)
    for peer in members {
      XCTAssertTrue(
        peer.consumeCoordinatorCandidate(
          receipt.publicValue, candidate: submission.candidate,
          requestID: "creation-\(peer.myMailboxAddress?.hexEncoded ?? "")"))
    }
    return try XCTUnwrap(owner.groups.first)
  }

  /// Carries the invitations in `invited` to `members` and brings each into
  /// `owner`'s group. Returns the commit that added them, for the members who
  /// were already in it.
  func admit(
    _ members: [SessionManager], to owner: SessionManager, invited: PigeonCoreOutput,
    through coordinator: TestCoordinator
  ) throws -> (GroupRelayProtocol.CoordinatorReceipt, PigeonGroupCoordinatorSubmission) {
    XCTAssertEqual(invited.outbound.filter { $0.kind == .pairwise }.count, members.count)
    for peer in members {
      let request = try XCTUnwrap(
        invited.outbound.first {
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
          $0.kind == .pairwise && $0.destination == owner.myMailboxAddress
        })
      XCTAssertEqual(
        owner.consumePairwiseMessage(
          material.payload, requestID: "join-material-\(peer.myMailboxAddress?.hexEncoded ?? "")"),
        .consumed)
    }

    let (receipt, submission) = try order(owner, through: coordinator)

    let dropItem = try XCTUnwrap(
      try XCTUnwrap(owner.coreClient).stateSnapshot().pendingOutbound.first {
        $0.kind == .groupWelcomeDrop
      })
    guard case .welcomeDeposit(let deposit) = try dropItem.relayAction() else {
      XCTFail("Expected a Welcome deposit")
      throw RelayError.protocolError
    }
    XCTAssertEqual(Int(deposit.readers), members.count)
    XCTAssertTrue(owner.acknowledgeCoreOutbound(dropItem.id))
    let welcomed = try XCTUnwrap(owner.coreClient).stateSnapshot()
    for peer in members {
      let notice = try XCTUnwrap(
        welcomed.pendingOutbound.first {
          $0.kind == .pairwise && $0.destination == peer.myMailboxAddress
            && $0.id
              != invited.outbound.first {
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
    }
    return (receipt, submission)
  }

  /// `coordinator` orders `submitter`'s pending coordinator submission, and
  /// the submitter applies its receipt and forgets the submission, as its
  /// relay session would.
  @discardableResult
  func order(
    _ submitter: SessionManager, through coordinator: TestCoordinator
  ) throws -> (GroupRelayProtocol.CoordinatorReceipt, PigeonGroupCoordinatorSubmission) {
    let item = try XCTUnwrap(
      try XCTUnwrap(submitter.coreClient).stateSnapshot().pendingOutbound.first {
        $0.kind == .groupCoordinator
      })
    guard case .coordinatorSubmission(let submission) = try item.relayAction() else {
      XCTFail("Expected a coordinator submission")
      throw RelayError.protocolError
    }
    let receipt = try coordinator.order(submission)
    XCTAssertTrue(
      submitter.consumeCoordinatorCandidate(
        receipt.publicValue, candidate: submission.candidate, requestID: "\(item.id):receipt"))
    XCTAssertTrue(submitter.acknowledgeCoreOutbound(item.id))
    return (receipt, submission)
  }
}
