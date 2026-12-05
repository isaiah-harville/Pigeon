import Foundation
import SwiftProtobuf

/// pigeon-core's `PROTOCOL_VERSION`.
let pigeonCoreProtocolVersion: UInt32 = 2
/// ML-DSA-65 public key and signature sizes (FIPS 204).
public let pigeonSigningPublicKeyBytes = 1952
public let pigeonSignatureBytes = 3309

public enum PigeonCoreWireError: Error, Equatable, Sendable {
  case invalidCommandBody
  case missingEventBody
  case invalidOutboundKind(Int)
  case invalidPolicyChangeKind(Int)
  case invalidDirectTransportMode(Int)
  case invalidPairwiseRelationship(Int)
  case notRelayAction(PigeonCoreOutboundKind)
  case malformedRelayAction
  case invalidGroupMessageOutcome(Int)
  case invalidGroupInviteEnvelopeOutcome(Int)
}

extension FfiClient {
  public func execute(_ command: PigeonCoreCommand) throws -> PigeonCoreOutput {
    let proto = try command.proto()
    let encoded = try proto.serializedData()
    let output = try Pigeon_Wire_V1_ClientOutput(serializedBytes: execute(command: encoded))
    return try PigeonCoreOutput(proto: output)
  }

  public func stateSnapshot() throws -> PigeonCoreSnapshot {
    let proto = try Pigeon_Wire_V1_ClientSnapshot(serializedBytes: snapshot())
    return try PigeonCoreSnapshot(proto: proto)
  }

  /// Signs a relay-issued nonce with the authenticated capability for this
  /// group. Transcript construction and private-key access remain in Rust.
  public func relayChallengeSignature(groupID: Data, nonce: Data) throws -> Data {
    try signGroupRelayChallenge(groupId: groupID, nonce: nonce)
  }

  public func inviteMailboxChallengeSignature(address: Data, nonce: Data) throws -> Data {
    try signGroupInviteMailboxChallenge(address: address, nonce: nonce)
  }
}

extension PigeonCoreOutput {
  init(proto: Pigeon_Wire_V1_ClientOutput) throws {
    checkpointGeneration = proto.checkpointGeneration
    events = try proto.events.map(PigeonCoreEvent.init(proto:))
    outbound = proto.outbound.map(PigeonCoreOutboundItem.init(proto:))
    switch proto.groupMessageOutcome {
    case .unspecified: groupMessageOutcome = .unspecified
    case .accepted: groupMessageOutcome = .accepted
    case .rejected: groupMessageOutcome = .rejected
    case .UNRECOGNIZED(let value): throw PigeonCoreWireError.invalidGroupMessageOutcome(value)
    }
    switch proto.inviteEnvelopeOutcome {
    case .unspecified: inviteEnvelopeOutcome = .unspecified
    case .accepted: inviteEnvelopeOutcome = .accepted
    case .rejected: inviteEnvelopeOutcome = .rejected
    case .UNRECOGNIZED(let value):
      throw PigeonCoreWireError.invalidGroupInviteEnvelopeOutcome(value)
    }
  }
}

extension PigeonCreateGroup {
  func proto() -> Pigeon_Wire_V1_CreateGroup {
    var body = Pigeon_Wire_V1_CreateGroup()
    body.name = name
    body.memberIdentities = memberIdentities
    body.relayURL = relayURL
    body.meshEnabled = meshEnabled
    body.coordinatorPublicKey = coordinatorPublicKey
    return body
  }
}

extension PigeonAcknowledgeEffects {
  func proto() -> Pigeon_Wire_V1_AcknowledgeEffects {
    var body = Pigeon_Wire_V1_AcknowledgeEffects()
    body.outboundItemIds = outboundItemIDs
    body.eventIds = eventIDs
    return body
  }
}

extension PigeonCoreOutboundItem {
  init(proto: Pigeon_Wire_V1_OutboundItem) {
    id = proto.itemID
    kind = PigeonCoreOutboundKind(proto: proto.kind)
    relayURL = proto.relayURL
    destination = proto.destination
    payload = proto.payload
    localOnly = proto.localOnly
    delivery = PigeonCoreOutboundDelivery(proto: proto.delivery)
  }

  /// The delivery `pigeon_client::route` chooses for this item, shared with
  /// the terminal client and the SDK. Throws `RouteError` when no transport
  /// serves it; the item then stays pending in the core.
  public func route() throws -> OutboundRoute {
    try routeOutboundItem(
      kind: kind.wireValue, relayUrl: relayURL, destination: destination, payload: payload,
      localOnly: localOnly)
  }

  public func relayAction() throws -> PigeonCoreRelayAction {
    switch try route() {
    case .groupAppend(let coordinationID, let ciphertext):
      return .append(
        PigeonGroupRelayAppend(coordinationID: coordinationID, ciphertext: ciphertext))
    case .groupRegistration(_, let registration):
      return .registration(PigeonGroupRelayRegistration(registration))
    case .groupControl(let control):
      return .control(PigeonGroupRelayControl(control))
    case .coordinatorSubmit(let coordinationID, let claimedBaseEpoch, let candidate):
      return .coordinatorSubmission(
        PigeonGroupCoordinatorSubmission(
          coordinationID: coordinationID, claimedBaseEpoch: claimedBaseEpoch,
          candidate: candidate))
    case .coordinatorFetch(let coordinationID, let groupID, let fromEpoch, let throughEpoch):
      return .coordinatorFetch(
        PigeonGroupCoordinatorFetch(
          coordinationID: coordinationID, groupID: groupID, fromEpoch: fromEpoch,
          throughEpoch: throughEpoch))
    case .welcomeDeposit(let coordinationID, let locator, let welcome, let readers):
      return .welcomeDeposit(
        PigeonGroupWelcomeDeposit(
          coordinationID: coordinationID, locator: locator, welcome: welcome, readers: readers))
    case .pairwise, .welcomeFetch, .invitePublish:
      throw PigeonCoreWireError.notRelayAction(kind)
    }
  }
}

extension PigeonGroupRelayCapability {
  init(_ routed: RoutedCapability) {
    self.init(
      capabilityID: routed.capabilityId, publicKey: routed.publicKey,
      canAppend: routed.canAppend, canRead: routed.canRead, canControl: routed.canControl)
  }
}

extension PigeonGroupRelayRegistration {
  init(_ routed: RoutedRegistration) {
    self.init(
      coordinationID: routed.coordinationId,
      capabilities: routed.capabilities.map(PigeonGroupRelayCapability.init),
      signature: routed.signature, authorizationGeneration: routed.authorizationGeneration,
      permanentControllerPublicKey: routed.permanentControllerPublicKey)
  }
}

extension PigeonGroupRelayControl {
  init(_ routed: RoutedControl) {
    self.init(
      coordinationID: routed.coordinationId, kind: PigeonGroupRelayControlKind(raw: routed.kind),
      publicKey: routed.publicKey,
      capabilities: routed.capabilities.map(PigeonGroupRelayCapability.init),
      expectedGeneration: routed.expectedGeneration, newGeneration: routed.newGeneration,
      permanentControllerPublicKey: routed.permanentControllerPublicKey)
  }
}

extension PigeonGroupRelayControlKind {
  init(raw: Int32) {
    switch Pigeon_Wire_V1_GroupRelayControlKind(rawValue: Int(raw)) {
    case .unspecified: self = .unspecified
    case .replaceAll: self = .replaceAll
    case .revokeAll: self = .revokeAll
    default: self = .unknown(Int(raw))
    }
  }
}

extension PigeonCoreEvent {
  init(proto: Pigeon_Wire_V1_AppEvent) throws {
    id = proto.eventID
    switch proto.body {
    case .groupCreated(let event):
      body = .groupCreated(PigeonGroupCreatedEvent(proto: event))
    case .groupMessageReceived(let event):
      body = .groupMessageReceived(PigeonGroupMessageReceivedEvent(proto: event))
    case .groupReactionReceived(let event):
      body = .groupReactionReceived(PigeonGroupReactionReceivedEvent(proto: event))
    case .groupPolicyChanged(let event):
      body = .groupPolicyChanged(PigeonGroupPolicyChangedEvent(proto: event))
    case .groupDeliveryChanged(let event):
      body = .groupDeliveryChanged(PigeonGroupDeliveryChangedEvent(proto: event))
    case .groupSecurityWarning(let event):
      body = .groupSecurityWarning(PigeonGroupSecurityWarningEvent(proto: event))
    case .groupInviteeNotAdded(let event):
      body = .groupInviteeNotAdded(PigeonGroupInviteeNotAddedEvent(proto: event))
    case .directApplicationReceived(let event):
      body = .directApplicationReceived(
        PigeonDirectApplicationReceivedEvent(
          senderIdentity: event.senderIdentity,
          senderMemberID: event.senderMemberID,
          application: try PigeonDirectApplication(proto: event.application),
          senderContactCard: event.senderContactCard))
    case .groupMessageEdited(let event):
      body = .groupMessageEdited(PigeonGroupMessageEditedEvent(proto: event))
    case .groupMessageDeleted(let event):
      body = .groupMessageDeleted(PigeonGroupMessageDeletedEvent(proto: event))
    case .groupMessagesRead(let event):
      body = .groupMessagesRead(PigeonGroupMessagesReadEvent(proto: event))
    case .groupTypingChanged(let event):
      body = .groupTypingChanged(PigeonGroupTypingChangedEvent(proto: event))
    case nil:
      throw PigeonCoreWireError.missingEventBody
    }
  }
}

extension PigeonGroupCreatedEvent {
  init(proto: Pigeon_Wire_V1_GroupCreated) {
    self.init(
      groupID: proto.groupID, ownerIdentity: proto.ownerIdentity, name: proto.name,
      relayURL: proto.relayURL, meshEnabled: proto.meshEnabled, epoch: proto.epoch,
      policyRevision: proto.policyRevision)
  }
}

extension PigeonGroupMessageReceivedEvent {
  init(proto: Pigeon_Wire_V1_GroupMessageReceived) {
    self.init(
      groupID: proto.groupID, messageID: proto.messageID,
      senderIdentity: proto.senderIdentity, body: proto.body,
      replyToMessageID: proto.replyToMessageID.nilIfEmpty, epoch: proto.epoch,
      linkPreview: proto.hasLinkPreview ? PigeonLinkPreview(proto: proto.linkPreview) : nil,
      attachments: proto.attachments.map(PigeonAttachmentPointer.init(proto:)))
  }
}

extension PigeonGroupReactionReceivedEvent {
  init(proto: Pigeon_Wire_V1_GroupReactionReceived) {
    self.init(
      groupID: proto.groupID, messageID: proto.messageID,
      senderIdentity: proto.senderIdentity, targetMessageID: proto.targetMessageID,
      reaction: proto.reaction, epoch: proto.epoch)
  }
}

extension PigeonGroupPolicyChangedEvent {
  init(proto: Pigeon_Wire_V1_GroupPolicyChanged) {
    self.init(
      kind: PigeonGroupPolicyChangeKind(proto: proto.kind), groupID: proto.groupID,
      actorIdentity: proto.actorIdentity, subjectIdentity: proto.subjectIdentity,
      epoch: proto.epoch, policyRevision: proto.policyRevision, name: proto.name,
      meshEnabled: proto.meshEnabled, relayURL: proto.relayURL)
  }
}

extension PigeonGroupDeliveryChangedEvent {
  init(proto: Pigeon_Wire_V1_GroupDeliveryChanged) {
    self.init(
      groupID: proto.groupID, messageID: proto.messageID,
      state: PigeonGroupDeliveryState(proto: proto.state), epoch: proto.epoch,
      deliveredCount: proto.deliveredCount, intendedCount: proto.intendedCount)
  }
}

extension PigeonGroupPolicyChangeKind {
  init(proto: Pigeon_Wire_V1_GroupPolicyChangeKind) {
    switch proto {
    case .unspecified: self = .unspecified
    case .memberAdded: self = .memberAdded
    case .memberRemoved: self = .memberRemoved
    case .memberLeft: self = .memberLeft
    case .adminPromoted: self = .adminPromoted
    case .adminDemoted: self = .adminDemoted
    case .nameChanged: self = .nameChanged
    case .meshChanged: self = .meshChanged
    case .relayChanged: self = .relayChanged
    case .dissolved: self = .dissolved
    case .UNRECOGNIZED(let raw): self = .unknown(raw)
    }
  }

  func proto() throws -> Pigeon_Wire_V1_GroupPolicyChangeKind {
    switch self {
    case .unspecified: return .unspecified
    case .memberAdded: return .memberAdded
    case .memberRemoved: return .memberRemoved
    case .memberLeft: return .memberLeft
    case .adminPromoted: return .adminPromoted
    case .adminDemoted: return .adminDemoted
    case .nameChanged: return .nameChanged
    case .meshChanged: return .meshChanged
    case .relayChanged: return .relayChanged
    case .dissolved: return .dissolved
    case .unknown(let raw): throw PigeonCoreWireError.invalidPolicyChangeKind(raw)
    }
  }
}

extension PigeonGroupDeliveryState {
  init(proto: Pigeon_Wire_V1_GroupDeliveryState) {
    switch proto {
    case .unspecified: self = .unspecified
    case .sending: self = .sending
    case .sent: self = .sent
    case .deliveredTo: self = .deliveredTo
    case .delivered: self = .delivered
    case .failed: self = .failed
    case .expired: self = .expired
    case .UNRECOGNIZED(let raw): self = .unknown(raw)
    }
  }
}
