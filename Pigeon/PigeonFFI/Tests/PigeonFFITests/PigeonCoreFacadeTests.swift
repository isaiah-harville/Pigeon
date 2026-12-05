import CryptoKit
import Foundation
import XCTest

@testable import PigeonFFI

final class PigeonCoreFacadeTests: XCTestCase {
  private final class Identity: PlatformIdentity, @unchecked Sendable {
    private let key = try! MLDSA65.PrivateKey()
    private let mls = try! MLDSA65.PrivateKey()

    func ensurePublicKey(purpose: IdentityPurposeRequest) -> Data {
      if purpose.kind == .mls { return mls.publicKey.rawRepresentation }
      return key.publicKey.rawRepresentation
    }

    func sign(purpose: IdentityPurposeRequest, message: Data) throws -> Data {
      if purpose.kind == .mls { return try mls.signature(for: message) }
      return try key.signature(for: message)
    }
  }

  private final class Store: CheckpointStore, @unchecked Sendable {
    private let lock = NSLock()
    private var checkpoint: Checkpoint?

    func load() -> Checkpoint? {
      lock.withLock { checkpoint }
    }

    func replace(expectedGeneration: UInt64, next: Checkpoint) throws {
      try lock.withLock {
        guard checkpoint?.generation ?? 0 == expectedGeneration else {
          throw PlatformError.Conflict
        }
        checkpoint = next
      }
    }
  }

  func testPublicFacadeRefusesAGroupWithMembersWhoAreNotContacts() throws {
    let client = try PigeonCoreClient(identity: Identity(), store: Store())
    let command = PigeonCoreCommand(
      id: "public-create",
      body: .createGroup(
        PigeonCreateGroup(
          name: "Birds",
          memberIdentities: [
            try MLDSA65.PrivateKey().publicKey.rawRepresentation,
            try MLDSA65.PrivateKey().publicKey.rawRepresentation,
          ],
          relayURL: "https://relay.example",
          meshEnabled: false,
          coordinatorPublicKey: try MLDSA65.PrivateKey().publicKey.rawRepresentation)))

    XCTAssertThrowsError(try client.execute(command)) { error in
      XCTAssertEqual(error as? PigeonError, .InvalidKey)
    }
    let snapshot = try client.stateSnapshot()
    XCTAssertEqual(snapshot.checkpointGeneration, 0)
    XCTAssertTrue(snapshot.pendingOutbound.isEmpty)
  }

  func testBeginGroupRecoveryCommandPreservesReplacementCoordinatorContext() throws {
    let command = PigeonCoreCommand(
      id: "begin-recovery",
      body: .beginGroupRecovery(
        PigeonBeginGroupRecovery(
          groupID: Data(repeating: 1, count: 32),
          replacementRelayURL: "https://replacement-relay.example",
          replacementCoordinationID: Data(repeating: 2, count: 32),
          replacementCoordinatorPublicKey: Data(repeating: 3, count: 32))))

    let proto = try command.proto()

    XCTAssertEqual(proto.beginGroupRecovery.groupID, Data(repeating: 1, count: 32))
    XCTAssertEqual(
      proto.beginGroupRecovery.replacementRelayURL,
      "https://replacement-relay.example")
    XCTAssertEqual(
      proto.beginGroupRecovery.replacementCoordinationID,
      Data(repeating: 2, count: 32))
    XCTAssertEqual(
      proto.beginGroupRecovery.replacementCoordinatorPublicKey,
      Data(repeating: 3, count: 32))
  }

  func testFlushGroupAcknowledgementsEncodesOneGroupOrEveryGroup() throws {
    let one = try PigeonCoreCommand(
      id: "flush-one",
      body: .flushGroupAcknowledgements(groupID: Data(repeating: 4, count: 32))
    ).proto()
    XCTAssertEqual(one.flushGroupAcknowledgements.groupID, Data(repeating: 4, count: 32))

    let every = try PigeonCoreCommand(
      id: "flush-every", body: .flushGroupAcknowledgements(groupID: nil)
    ).proto()
    guard case .flushGroupAcknowledgements(let flush)? = every.body else {
      return XCTFail("expected a flush command")
    }
    XCTAssertTrue(flush.groupID.isEmpty)
  }

  func testInviteCommandsAndSnapshotMapAcrossProtobuf() throws {
    let groupID = Data(repeating: 1, count: 32)
    let create = try PigeonCoreCommand(
      id: "invite",
      body: .createGroupInvite(
        PigeonCreateGroupInvite(
          groupID: groupID, publicMode: false,
          expiresAtMilliseconds: 200, nowMilliseconds: 100))
    )
    .proto()
    XCTAssertEqual(create.createGroupInvite.groupID, groupID)
    XCTAssertEqual(create.createGroupInvite.mode, .private)

    let request = try PigeonCoreCommand(
      id: "receive",
      body: .applyGroupInviteInboxEnvelope(
        PigeonApplyGroupInviteInboxEnvelope(
          inboxAddress: groupID, ciphertext: Data([2]), nowMilliseconds: 100))
    )
    .proto()
    XCTAssertEqual(request.applyGroupInviteInboxEnvelope.inboxAddress, groupID)
    XCTAssertEqual(request.applyGroupInviteInboxEnvelope.ciphertext, Data([2]))

    var proto = Pigeon_Wire_V1_ClientSnapshot()
    var invite = Pigeon_Wire_V1_GroupInviteState()
    invite.ticket = Data([3])
    var pending = Pigeon_Wire_V1_GroupInviteRequestState()
    pending.requestID = Data([4])
    pending.requesterIdentity = Data([5])
    pending.progress = .pending
    invite.requests = [pending]
    proto.groupInvites = [invite]
    let snapshot = try PigeonCoreSnapshot(proto: proto)
    XCTAssertEqual(snapshot.groupInvites[0].ticket, Data([3]))
    XCTAssertEqual(snapshot.groupInvites[0].requests[0].progress, .pending)

    var output = Pigeon_Wire_V1_ClientOutput()
    output.inviteEnvelopeOutcome = .rejected
    XCTAssertEqual(try PigeonCoreOutput(proto: output).inviteEnvelopeOutcome, .rejected)
  }

  func testFacadeMapsEveryEventAndPreservesUnknownEnums() throws {
    var output = Pigeon_Wire_V1_ClientOutput()
    output.checkpointGeneration = 12
    output.events = eventFixtures()
    var outbound = Pigeon_Wire_V1_OutboundItem()
    outbound.itemID = "future"
    outbound.kind = .UNRECOGNIZED(73)
    output.outbound = [outbound]

    let mapped = try PigeonCoreOutput(proto: output)

    XCTAssertEqual(mapped.checkpointGeneration, 12)
    XCTAssertEqual(
      mapped.events.map(\.id),
      [
        "created", "message", "reaction", "policy", "delivery", "warning", "not-added",
      ])
    assertEventBodies(mapped.events)
    XCTAssertEqual(mapped.outbound.map(\.kind), [.unknown(73)])
  }

  private func eventFixtures() -> [Pigeon_Wire_V1_AppEvent] {
    var created = Pigeon_Wire_V1_GroupCreated()
    created.groupID = Data([1])
    created.ownerIdentity = Data([2])
    created.name = "Birds"
    created.relayURL = "https://relay.example"
    created.meshEnabled = true
    created.epoch = 3
    created.policyRevision = 4

    var message = Pigeon_Wire_V1_GroupMessageReceived()
    message.groupID = Data([1])
    message.messageID = "message"
    message.senderIdentity = Data([3])
    message.body = Data("hello".utf8)
    message.replyToMessageID = "parent"
    message.epoch = 5
    message.linkPreview.url = "https://pigeon.example"
    message.linkPreview.title = "Pigeon"

    var reaction = Pigeon_Wire_V1_GroupReactionReceived()
    reaction.groupID = Data([1])
    reaction.messageID = "reaction"
    reaction.senderIdentity = Data([4])
    reaction.targetMessageID = "message"
    reaction.reaction = "bird"
    reaction.epoch = 6

    return [
      event(id: "created", body: .groupCreated(created)),
      event(id: "message", body: .groupMessageReceived(message)),
      event(id: "reaction", body: .groupReactionReceived(reaction)),
      event(id: "policy", body: .groupPolicyChanged(policyFixture())),
      event(id: "delivery", body: .groupDeliveryChanged(deliveryFixture())),
      event(id: "warning", body: .groupSecurityWarning(warningFixture())),
      event(id: "not-added", body: .groupInviteeNotAdded(notAddedFixture())),
    ]
  }

  private func notAddedFixture() -> Pigeon_Wire_V1_GroupInviteeNotAdded {
    var notAdded = Pigeon_Wire_V1_GroupInviteeNotAdded()
    notAdded.groupID = Data([1])
    notAdded.inviteeIdentity = Data([8])
    notAdded.reason = "invalid key"
    notAdded.epoch = 12
    return notAdded
  }

  private func policyFixture() -> Pigeon_Wire_V1_GroupPolicyChanged {
    var policy = Pigeon_Wire_V1_GroupPolicyChanged()
    policy.kind = .UNRECOGNIZED(71)
    policy.groupID = Data([1])
    policy.actorIdentity = Data([5])
    policy.subjectIdentity = Data([6])
    policy.epoch = 7
    policy.policyRevision = 8
    policy.name = "Flock"
    policy.relayURL = "https://relay-two.example"
    return policy
  }

  private func deliveryFixture() -> Pigeon_Wire_V1_GroupDeliveryChanged {
    var delivery = Pigeon_Wire_V1_GroupDeliveryChanged()
    delivery.groupID = Data([1])
    delivery.messageID = "message"
    delivery.state = .UNRECOGNIZED(72)
    delivery.epoch = 9
    delivery.deliveredCount = 2
    delivery.intendedCount = 3
    return delivery
  }

  private func warningFixture() -> Pigeon_Wire_V1_GroupSecurityWarning {
    var warning = Pigeon_Wire_V1_GroupSecurityWarning()
    warning.groupID = Data([1])
    warning.code = 10
    warning.evidenceID = Data([7])
    warning.epoch = 11
    return warning
  }

  private func assertEventBodies(_ events: [PigeonCoreEvent]) {
    XCTAssertEqual(
      events[0].body,
      .groupCreated(
        PigeonGroupCreatedEvent(
          groupID: Data([1]), ownerIdentity: Data([2]), name: "Birds",
          relayURL: "https://relay.example", meshEnabled: true, epoch: 3, policyRevision: 4)))
    XCTAssertEqual(
      events[1].body,
      .groupMessageReceived(
        PigeonGroupMessageReceivedEvent(
          groupID: Data([1]), messageID: "message", senderIdentity: Data([3]),
          body: Data("hello".utf8), replyToMessageID: "parent", epoch: 5,
          linkPreview: PigeonLinkPreview(
            url: "https://pigeon.example", title: "Pigeon", siteName: "", description: "",
            imageAttachmentIndex: nil))))
    XCTAssertEqual(
      events[2].body,
      .groupReactionReceived(
        PigeonGroupReactionReceivedEvent(
          groupID: Data([1]), messageID: "reaction", senderIdentity: Data([4]),
          targetMessageID: "message", reaction: "bird", epoch: 6)))
    XCTAssertEqual(
      events[3].body,
      .groupPolicyChanged(
        PigeonGroupPolicyChangedEvent(
          kind: .unknown(71), groupID: Data([1]), actorIdentity: Data([5]),
          subjectIdentity: Data([6]), epoch: 7, policyRevision: 8, name: "Flock",
          meshEnabled: false, relayURL: "https://relay-two.example")))
    XCTAssertEqual(
      events[4].body,
      .groupDeliveryChanged(
        PigeonGroupDeliveryChangedEvent(
          groupID: Data([1]), messageID: "message", state: .unknown(72), epoch: 9,
          deliveredCount: 2, intendedCount: 3)))
    XCTAssertEqual(
      events[5].body,
      .groupSecurityWarning(
        PigeonGroupSecurityWarningEvent(
          groupID: Data([1]), code: 10, evidenceID: Data([7]), epoch: 11)))
    XCTAssertEqual(
      events[6].body,
      .groupInviteeNotAdded(
        PigeonGroupInviteeNotAddedEvent(
          groupID: Data([1]), inviteeIdentity: Data([8]), reason: "invalid key", epoch: 12)))
  }

  private func event(
    id: String,
    body: Pigeon_Wire_V1_AppEvent.OneOf_Body
  ) -> Pigeon_Wire_V1_AppEvent {
    var event = Pigeon_Wire_V1_AppEvent()
    event.version = 1
    event.eventID = id
    event.body = body
    return event
  }
}

extension PigeonCoreFacadeTests {
  func testOutboundRelayActionsDecodeIntoPublicTransportValues() throws {
    var capability = Pigeon_Wire_V1_GroupRelayCapability()
    capability.capabilityID = Data(repeating: 6, count: 32)
    capability.publicKey = Data(repeating: 1, count: pigeonSigningPublicKeyBytes)
    capability.canAppend = true
    capability.canRead = true
    var registration = Pigeon_Wire_V1_GroupRelayRegistration()
    registration.version = 2
    registration.coordinationID = Data(repeating: 2, count: 32)
    registration.capabilities = [capability]
    registration.signature = Data(repeating: 3, count: pigeonSignatureBytes)
    registration.permanentControllerPublicKey = capability.publicKey

    var control = Pigeon_Wire_V1_GroupRelayControl()
    control.version = 2
    control.coordinationID = Data(repeating: 2, count: 32)
    control.kind = .replaceAll
    control.capabilities = [capability]
    control.expectedGeneration = 4
    control.newGeneration = 5
    control.permanentControllerPublicKey = capability.publicKey

    var submission = Pigeon_Wire_V1_GroupCoordinatorSubmission()
    submission.version = pigeonCoreProtocolVersion
    submission.claimedBaseEpoch = 7
    submission.candidate = Data([5, 6])

    var fetch = Pigeon_Wire_V1_GroupEpochFetch()
    fetch.version = pigeonCoreProtocolVersion
    fetch.groupID = Data(repeating: 7, count: 32)
    fetch.fromEpoch = 8
    fetch.throughEpoch = 10

    let coordinationID = Data(repeating: 2, count: 32)
    let actions = try [
      outbound(
        kind: .groupRelayRegistration, destination: coordinationID,
        payload: registration.serializedData()),
      outbound(
        kind: .groupRelayControl, destination: coordinationID,
        payload: control.serializedData()),
      outbound(
        kind: .groupCoordinator, destination: coordinationID,
        payload: submission.serializedData()),
      outbound(
        kind: .groupCoordinator, destination: coordinationID,
        payload: fetch.serializedData()),
      outbound(kind: .groupMessage, destination: coordinationID, payload: Data([8, 9])),
    ].map { try PigeonCoreOutboundItem(proto: $0).relayAction() }

    assertRelayActions(actions, coordinationID: coordinationID)
  }

  private func assertRelayActions(
    _ actions: [PigeonCoreRelayAction],
    coordinationID: Data
  ) {
    XCTAssertEqual(
      actions[0],
      .registration(
        PigeonGroupRelayRegistration(
          coordinationID: coordinationID,
          capabilities: [
            PigeonGroupRelayCapability(
              capabilityID: Data(repeating: 6, count: 32),
              publicKey: Data(repeating: 1, count: pigeonSigningPublicKeyBytes), canAppend: true,
              canRead: true, canControl: false)
          ],
          signature: Data(repeating: 3, count: pigeonSignatureBytes), authorizationGeneration: 0,
          permanentControllerPublicKey: Data(repeating: 1, count: pigeonSigningPublicKeyBytes))))
    XCTAssertEqual(
      actions[1],
      .control(
        PigeonGroupRelayControl(
          coordinationID: coordinationID, kind: .replaceAll, publicKey: Data(),
          capabilities: [
            PigeonGroupRelayCapability(
              capabilityID: Data(repeating: 6, count: 32),
              publicKey: Data(repeating: 1, count: pigeonSigningPublicKeyBytes), canAppend: true,
              canRead: true, canControl: false)
          ], expectedGeneration: 4, newGeneration: 5,
          permanentControllerPublicKey: Data(repeating: 1, count: pigeonSigningPublicKeyBytes))))
    XCTAssertEqual(
      actions[2],
      .coordinatorSubmission(
        PigeonGroupCoordinatorSubmission(
          coordinationID: coordinationID, claimedBaseEpoch: 7,
          candidate: Data([5, 6]))))
    XCTAssertEqual(
      actions[3],
      .coordinatorFetch(
        PigeonGroupCoordinatorFetch(
          coordinationID: coordinationID, groupID: Data(repeating: 7, count: 32),
          fromEpoch: 8, throughEpoch: 10)))
    XCTAssertEqual(
      actions[4],
      .append(PigeonGroupRelayAppend(coordinationID: coordinationID, ciphertext: Data([8, 9]))))
  }

  private func outbound(
    kind: Pigeon_Wire_V1_OutboundKind,
    destination: Data,
    payload: Data
  ) -> Pigeon_Wire_V1_OutboundItem {
    var item = Pigeon_Wire_V1_OutboundItem()
    item.kind = kind
    item.relayURL = "https://relay.example"
    item.destination = destination
    item.payload = payload
    return item
  }

  func testPublicFacadeReadsSnapshotWithoutChangingGeneration() throws {
    let client = try PigeonCoreClient(identity: Identity(), store: Store())

    let snapshot = try client.stateSnapshot()

    XCTAssertEqual(snapshot, PigeonCoreSnapshot(checkpointGeneration: 0, groups: []))
    XCTAssertEqual(try client.checkpointGeneration(), 0)
  }

  func testRelayChallengeSigningRejectsMalformedHostInputs() throws {
    let client = try PigeonCoreClient(identity: Identity(), store: Store())

    XCTAssertThrowsError(
      try client.relayChallengeSignature(
        groupID: Data(repeating: 1, count: 31),
        nonce: Data(repeating: 2, count: 32)))
    XCTAssertThrowsError(
      try client.relayChallengeSignature(
        groupID: Data(repeating: 1, count: 32),
        nonce: Data(repeating: 2, count: 31)))
  }

  func testCoordinatorCandidateFactoryBuildsCoreInboundWithoutPublicProtobuf() throws {
    let receipt = PigeonCoordinatorReceipt(
      coordinationID: Data(repeating: 1, count: 32), sequence: 2,
      priorReceiptHash: Data(repeating: 3, count: 32), claimedBaseEpoch: 1,
      entryHash: Data(repeating: 4, count: 32),
      signature: Data(repeating: 5, count: pigeonSignatureBytes))
    let inbound = try PigeonApplyInbound.coordinatorCandidate(
      receipt: receipt, candidate: Data([6, 7]), requestID: "coordinator-2")

    XCTAssertEqual(inbound.kind, .groupCoordinator)
    XCTAssertEqual(inbound.requestID, "coordinator-2")
    let decoded = try Pigeon_Wire_V1_CoordinatorCandidate(serializedBytes: inbound.payload)
    XCTAssertEqual(decoded.receipt.coordinationID, receipt.coordinationID)
    XCTAssertEqual(decoded.receipt.sequence, 2)
    XCTAssertEqual(decoded.receipt.signature, receipt.signature)
    XCTAssertEqual(decoded.candidate, Data([6, 7]))
  }

  func testSnapshotMapsAuthenticatedGroupProjection() throws {
    var group = Pigeon_Wire_V1_GroupState()
    group.groupID = Data([1])
    group.ownerIdentity = Data([2])
    group.adminIdentities = [Data([2]), Data([3])]
    group.memberIdentities = [Data([2]), Data([3]), Data([4])]
    group.name = "Birds"
    group.relayURL = "https://relay.example"
    group.coordinationID = Data([5])
    group.meshEnabled = true
    group.epoch = 6
    group.policyRevision = 7
    group.dissolved = false
    group.capabilityPublicKey = Data([8])
    group.capabilityID = Data([10])
    group.coordinatorPublicKey = Data([9])
    group.coordinatorSequence = 11
    group.pendingInviteeIdentities = [Data([12])]
    var snapshot = Pigeon_Wire_V1_ClientSnapshot()
    snapshot.checkpointGeneration = 10
    snapshot.groups = [group]

    let mapped = try PigeonCoreSnapshot(proto: snapshot)

    XCTAssertEqual(
      mapped,
      PigeonCoreSnapshot(
        checkpointGeneration: 10,
        groups: [
          PigeonGroupState(
            groupID: Data([1]), ownerIdentity: Data([2]),
            adminIdentities: [Data([2]), Data([3])],
            memberIdentities: [Data([2]), Data([3]), Data([4])], name: "Birds",
            relayURL: "https://relay.example", coordinationID: Data([5]),
            meshEnabled: true, epoch: 6, policyRevision: 7, dissolved: false,
            capabilityPublicKey: Data([8]), capabilityID: Data([10]),
            coordinatorPublicKey: Data([9]), coordinatorSequence: 11,
            pendingInviteeIdentities: [Data([12])])
        ]))
  }
}
