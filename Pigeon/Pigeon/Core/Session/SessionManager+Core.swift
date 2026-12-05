import CryptoKit
import Foundation
import PigeonFFI

extension SessionManager {
  /// `pigeon-core` rejects command ids longer than this many bytes.
  static let maximumCoreCommandIDBytes = 128

  /// An over-long key is replaced by its SHA-256 so the id stays deterministic
  /// and the command idempotent for the same key.
  static func coreCommandID(_ prefix: String, _ key: String) -> String {
    let id = "\(prefix):\(key)"
    guard id.utf8.count > maximumCoreCommandIDBytes else { return id }
    let digest = Data(SHA256.hash(data: Data(key.utf8))).hexEncoded
    return "\(prefix):sha256-\(digest)"
  }

  static let maximumGroupMembers = 128
  static let maximumGroupMessageBytes = 64 * 1024

  enum GroupMessagingError: Error, Equatable {
    case invalidMessage
    case inactiveGroup
  }

  @discardableResult
  func createGroup(
    name: String,
    memberIDs: Set<Data>,
    relayURL: URL
  ) async throws -> PigeonCoreOutput {
    guard Self.isValidGroupName(name) else { throw GroupCreationError.invalidName }
    guard memberIDs.count < Self.maximumGroupMembers,
      myMemberID.map(memberIDs.contains) != true
    else { throw GroupCreationError.invalidRoster }
    guard GroupRelayTransport.endpoint(for: relayURL) != nil
    else { throw GroupCreationError.invalidRelay }

    let selected = memberIDs.compactMap { memberID in
      contacts.first { $0.id == memberID && $0.requestState == .none }
    }
    let memberIdentities = selected.compactMap { contact in
      contact.preferredRelayURL != nil || !contact.relayURLs.isEmpty
        ? contact.rootIdentity : nil
    }
    guard selected.count == memberIDs.count, memberIdentities.count == memberIDs.count
    else { throw GroupCreationError.unreachableMember }

    let coordinatorKey = try await resolveGroupCoordinatorKey(relayURL)
    guard GroupRelayCoordinatorKey.isValid(coordinatorKey) else {
      throw GroupCreationError.invalidCoordinatorKey
    }
    return try executeCore(
      PigeonCoreCommand(
        id: "create-group:\(UUID().uuidString.lowercased())",
        body: .createGroup(
          PigeonCreateGroup(
            name: name,
            memberIdentities: memberIdentities.sorted { $0.lexicographicallyPrecedes($1) },
            relayURL: relayURL.absoluteString,
            meshEnabled: false,
            coordinatorPublicKey: coordinatorKey))))
  }

  @discardableResult
  func sendGroupMessage(
    _ text: String,
    in group: PigeonGroupState,
    replyToMessageID: String?
  ) throws -> PigeonCoreOutput {
    try sendGroupMessage(text, in: group, replyToMessageID: replyToMessageID, linkPreview: nil)
  }

  @discardableResult
  func sendGroupMessage(
    _ text: String,
    in group: PigeonGroupState,
    replyToMessageID: String?,
    linkPreview: PigeonLinkPreview?
  ) throws -> PigeonCoreOutput {
    let body = Data(text.utf8)
    guard !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
      !body.isEmpty, body.count <= Self.maximumGroupMessageBytes
    else { throw GroupMessagingError.invalidMessage }
    guard !group.dissolved, group.memberIdentities.contains(myID) else {
      throw GroupMessagingError.inactiveGroup
    }
    let commandID = "send-group-message:\(UUID().uuidString.lowercased())"
    return try executeCore(
      PigeonCoreCommand(
        id: commandID,
        body: .sendGroupMessage(
          PigeonSendGroupMessage(
            groupID: group.groupID,
            messageID: commandID,
            body: body,
            senderTimestampMilliseconds: Int64(Date().timeIntervalSince1970 * 1_000),
            replyToMessageID: replyToMessageID, linkPreview: linkPreview))))
  }

  @discardableResult
  func changeGroupPolicy(
    _ kind: PigeonGroupPolicyChangeKind,
    in group: PigeonGroupState,
    subjectIdentity: Data,
    stringValue: String,
    boolValue: Bool
  ) throws -> PigeonCoreOutput {
    if kind == .nameChanged, !Self.isValidGroupName(stringValue) {
      throw GroupCreationError.invalidName
    }
    guard !group.dissolved else { throw GroupMessagingError.inactiveGroup }
    return try executeCore(
      PigeonCoreCommand(
        id: "change-group-policy:\(UUID().uuidString.lowercased())",
        body: .changeGroupPolicy(
          PigeonChangeGroupPolicy(
            groupID: group.groupID,
            kind: kind,
            subjectIdentity: subjectIdentity,
            stringValue: stringValue,
            boolValue: boolValue))))
  }

  private static func isValidGroupName(_ name: String) -> Bool {
    name.precomposedStringWithCanonicalMapping == name
      && name == name.trimmingCharacters(in: .whitespacesAndNewlines)
      && !name.isEmpty
      && !name.contains("  ")
      && name.unicodeScalars.count <= 64
      && name.utf8.count <= 256
  }

  func makePairwiseRelay() -> PairwiseRelayTransport {
    let transport = PairwiseRelayTransport(sender: myMailboxAddress ?? Data())
    transport.onEffectDelivered = { [weak self] itemID in
      self?.acknowledgeCoreOutbound(itemID) ?? false
    }
    transport.cardRelays = { [weak self] memberID in
      self?.contacts.first { $0.id == memberID }?.relayURLs ?? []
    }
    return transport
  }

  /// Registers app contacts the core does not know, so the two never disagree
  /// about who has a chat.
  func registerPairwiseContacts() throws {
    guard let coreClient else { throw PlatformError.Unavailable }
    let known = Set(try coreClient.stateSnapshot().pairwiseContacts.map(\.memberID))
    for contact in contacts where contact.requestState != .incoming && !known.contains(contact.id) {
      try registerPairwiseContact(contact)
    }
  }

  /// Each registration is its own command: after a removal the same card must
  /// register again and send a fresh KeyPackage.
  func registerPairwiseContact(_ contact: Contact) throws {
    let relayURL = (contact.preferredRelayURL ?? contact.relayURLs.first)?.absoluteString ?? ""
    try executeCore(
      PigeonCoreCommand(
        id: "register-pairwise-contact:\(UUID().uuidString.lowercased())",
        body: .registerPairwiseContact(
          PigeonRegisterPairwiseContact(
            contactCard: contact.card.encoded,
            relayURL: relayURL,
            relationship: contact.requestState == .outgoing ? .outgoingRequest : .contact,
            ownRelayURLs: relayURLs.prefix(4).map(\.absoluteString)))))
  }

  func setCorePairwiseRelationship(
    _ relationship: PigeonPairwiseRelationship, for memberID: Data
  ) throws {
    try executeCore(
      PigeonCoreCommand(
        id: "set-pairwise-relationship:\(UUID().uuidString.lowercased())",
        body: .setPairwiseRelationship(
          PigeonSetPairwiseRelationship(memberID: memberID, relationship: relationship))))
  }

  func makeGroupRelay() -> GroupRelayTransport {
    let transport = GroupRelayTransport { [weak self] groupID, nonce in
      guard let coreClient = self?.coreClient else {
        throw PlatformError.Unavailable
      }
      return try coreClient.relayChallengeSignature(groupID: groupID, nonce: nonce)
    }
    transport.onMessage = { [weak self] ciphertext, requestID in
      self?.consumeGroupRelayMessage(ciphertext, requestID: requestID) ?? .retry
    }
    transport.onCoordinatorCandidate = { [weak self] receipt, candidate, requestID in
      self?.consumeCoordinatorCandidate(
        receipt,
        candidate: candidate,
        requestID: requestID) ?? false
    }
    transport.onEffectDelivered = { [weak self] itemID in
      self?.acknowledgeCoreOutbound(itemID) ?? false
    }
    transport.onAuthenticated = { [weak self] groupID, capabilityID in
      self?.confirmGroupRelayAuthorization(groupID: groupID, capabilityID: capabilityID) ?? false
    }
    transport.onWelcomeFetched = { [weak self] itemID, welcome in
      self?.settleWelcomeFetch(itemID, welcome: welcome) ?? false
    }
    bindGroupRelayCapacityCallbacks(to: transport)
    return transport
  }

  func applyCoreSnapshot(_ snapshot: PigeonCoreSnapshot) {
    guard snapshot.checkpointGeneration >= coreSnapshotGeneration else { return }
    groups = snapshot.groups
    groupInvites = snapshot.groupInvites
    groupInviteJoins = snapshot.groupInviteJoins
    pendingGroupRegistrationIDs = pendingGroupRegistrations(in: snapshot)
    let sendersWithPendingEvents = Set(
      snapshot.pendingEvents.compactMap { event -> Data? in
        guard case .directApplicationReceived(let direct) = event.body else { return nil }
        return direct.senderMemberID
      })
    for state in snapshot.pairwiseContacts {
      guard let index = contacts.firstIndex(where: { $0.id == state.memberID }) else { continue }
      if !state.identity.isEmpty, contacts[index].rootIdentity != state.identity {
        contacts[index].rootIdentity = state.identity
      }
      switch state.relationship {
      case .contact:
        contacts[index].requestState = .none
        contacts[index].requestCreatedAt = nil
      case .incomingRequest:
        contacts[index].requestState = .incoming
        contacts[index].requestCreatedAt = contacts[index].requestCreatedAt ?? Date()
      case .outgoingRequest:
        contacts[index].requestState = .outgoing
      case .unknown:
        continue
      }
      if !sendersWithPendingEvents.contains(state.memberID) {
        contacts[index].introductionReceived = state.introductionReceived
        contacts[index].introductionSent = state.introductionSent
      }
    }
    coreSnapshotGeneration = snapshot.checkpointGeneration
  }

  @discardableResult
  func executeCore(_ command: PigeonCoreCommand) throws -> PigeonCoreOutput {
    guard !isIdentityMoveFrozen else { throw PlatformError.Unavailable }
    guard let coreClient else { throw PlatformError.Unavailable }
    let output = try coreClient.execute(command)
    let snapshot = try coreClient.stateSnapshot()
    guard snapshot.checkpointGeneration == output.checkpointGeneration else {
      throw PlatformError.InvalidOutput
    }
    applyCoreSnapshot(snapshot)
    let refreshed = try absorbCoreEvents(snapshot.pendingEvents) ?? snapshot
    groupRelay.reconfigure(snapshot: refreshed)
    reconfigureGroupInviteRelay(snapshot: refreshed)
    fanOutPairwiseMesh(snapshot: refreshed)
    if relay != nil {
      pairwiseRelay.reconfigure(snapshot: refreshed)
    }
    return output
  }

  /// Saves the reduced app history before removing the events from the core
  /// checkpoint, so a failed save leaves the events to replay.
  @discardableResult
  func absorbCoreEvents(_ events: [PigeonCoreEvent]) throws -> PigeonCoreSnapshot? {
    guard !events.isEmpty else { return nil }
    var candidate = groupConversations
    var directEvents: [PigeonDirectApplicationReceivedEvent] = []
    var arrivals: [(groupID: Data, entryID: String)] = []
    for event in events {
      if case .directApplicationReceived(let direct) = event.body {
        directEvents.append(direct)
        continue
      }
      if let arrival = try reduceGroupEvent(event, into: &candidate) { arrivals.append(arrival) }
    }
    if candidate != groupConversations {
      groupConversations = candidate
      guard persist() else { throw PlatformError.Unavailable }
    }
    for arrival in arrivals { announceGroupMessage(arrival.entryID, in: arrival.groupID) }
    for event in directEvents {
      try absorbDirectCoreEvent(event)
    }
    return try acknowledgeCoreEvents(events.map(\.id))
  }

  /// Returns the group and message id of a message from someone else that this
  /// event adds for the first time, so it can be announced after the save.
  private func reduceGroupEvent(
    _ event: PigeonCoreEvent, into candidate: inout [Data: GroupConversation]
  ) throws -> (groupID: Data, entryID: String)? {
    guard let groupID = groupID(for: event) else { throw PlatformError.InvalidOutput }
    var incoming: String?
    if case .groupMessageReceived(let received) = event.body, received.senderIdentity != myID {
      incoming = received.messageID
      scheduleGroupAcknowledgementFlush(for: groupID)
    }
    var conversation = candidate[groupID] ?? GroupConversation(id: groupID)
    let isNew = !conversation.hasProcessed(event.id)
    try GroupEventReducer.reduce(event, into: &conversation, localIdentity: myID)
    candidate[groupID] = conversation
    guard isNew, let incoming else { return nil }
    return (groupID, incoming)
  }

  func consumeGroupRelayMessage(_ ciphertext: Data, requestID: String) -> GroupRelayMessageOutcome {
    guard isUnlocked, isPersistenceHealthy else { return .retry }
    do {
      let output = try executeCore(
        PigeonCoreCommand(
          id: Self.coreCommandID("group-message", requestID),
          body: .applyInbound(
            PigeonApplyInbound(
              kind: .groupMessage,
              payload: ciphertext,
              requestID: requestID))))
      switch output.groupMessageOutcome {
      case .rejected: return .rejected
      case .accepted, .unspecified: return .accepted
      }
    } catch {
      return .retry
    }
  }

  func consumeCoordinatorCandidate(
    _ receipt: PigeonCoordinatorReceipt,
    candidate: Data,
    requestID: String
  ) -> Bool {
    guard isUnlocked, isPersistenceHealthy else { return false }
    // The core caps inbound request ids like command ids, and a receipt's
    // request id embeds an effect id that can already be at that cap.
    let commandID = Self.coreCommandID("group-coordinator", requestID)
    do {
      let inbound = try PigeonApplyInbound.coordinatorCandidate(
        receipt: receipt,
        candidate: candidate,
        requestID: commandID,
        nowMilliseconds: Int64(Date().timeIntervalSince1970 * 1_000))
      try executeCore(PigeonCoreCommand(id: commandID, body: .applyInbound(inbound)))
      return true
    } catch {
      return false
    }
  }

  func acknowledgeCoreOutbound(_ itemID: String) -> Bool {
    guard isUnlocked, isPersistenceHealthy else { return false }
    do {
      try executeCore(
        PigeonCoreCommand(
          id: Self.coreCommandID("ack-outbound", itemID),
          body: .acknowledgeEffects(
            PigeonAcknowledgeEffects(outboundItemIDs: [itemID]))))
      return true
    } catch {
      return false
    }
  }

  private func acknowledgeCoreEvents(_ eventIDs: [String]) throws -> PigeonCoreSnapshot {
    guard !isIdentityMoveFrozen, let coreClient else { throw PlatformError.Unavailable }
    let encodedIDs = try JSONEncoder().encode(eventIDs)
    let digest = Data(SHA256.hash(data: encodedIDs)).hexEncoded
    _ = try coreClient.execute(
      PigeonCoreCommand(
        id: "ack-events:\(digest)",
        body: .acknowledgeEffects(
          PigeonAcknowledgeEffects(eventIDs: eventIDs))))
    let snapshot = try coreClient.stateSnapshot()
    applyCoreSnapshot(snapshot)
    return snapshot
  }

  private func groupID(for event: PigeonCoreEvent) -> Data? {
    switch event.body {
    case .groupCreated(let value): value.groupID
    case .groupMessageReceived(let value): value.groupID
    case .groupReactionReceived(let value): value.groupID
    case .groupPolicyChanged(let value): value.groupID
    case .groupDeliveryChanged(let value): value.groupID
    case .groupSecurityWarning(let value): value.groupID
    case .groupInviteeNotAdded(let value): value.groupID
    case .directApplicationReceived: nil
    }
  }
}
