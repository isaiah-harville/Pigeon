import CryptoKit
import Foundation
import PigeonClientSDK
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

  @discardableResult
  func createGroup(
    name: String,
    memberIDs: Set<Data>,
    relayURL: URL
  ) async throws -> PigeonCoreOutput {
    guard Self.isValidGroupName(name) else { throw GroupCreationError.invalidName }
    guard memberIDs.count < Self.maximumGroupMembers,
      !memberIDs.contains(myID)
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
            coordinatorPublicKey: coordinatorKey))))
  }

  @discardableResult
  func changeGroupPolicy(
    _ kind: PigeonGroupPolicyChangeKind,
    in group: ChatGroup,
    subject: Data?,
    stringValue: String
  ) throws -> PigeonCoreOutput {
    if kind == .nameChanged, !Self.isValidGroupName(stringValue) {
      throw GroupCreationError.invalidName
    }
    guard !group.dissolved else { throw GroupMessagingError.inactiveGroup }
    let subjectIdentity = try subject.map { try rootKey(of: $0, in: group.groupID) } ?? Data()
    return try executeCore(
      PigeonCoreCommand(
        id: "change-group-policy:\(UUID().uuidString.lowercased())",
        body: .changeGroupPolicy(
          PigeonChangeGroupPolicy(
            groupID: group.groupID,
            kind: kind,
            subjectIdentity: subjectIdentity,
            stringValue: stringValue))))
  }

  /// The core names people by root key. A member's comes from the group, and
  /// someone about to be added is a contact.
  private func rootKey(of member: Data, in groupID: Data) throws -> Data {
    if let key = memberRootKeys(in: groupID)[member] { return key }
    guard let key = contacts.first(where: { $0.id == member })?.rootIdentity else {
      throw GroupCreationError.unreachableMember
    }
    return key
  }

  func memberRootKeys(in groupID: Data) -> [Data: Data] {
    let keys = coreGroups.first { $0.groupID == groupID }?.memberIdentities ?? []
    return Dictionary(
      keys.compactMap { key in MemberID.of(rootKey: key).map { ($0, key) } }
    ) { first, _ in first }
  }

  private static func isValidGroupName(_ name: String) -> Bool {
    name.precomposedStringWithCanonicalMapping == name
      && name == name.trimmingCharacters(in: .whitespacesAndNewlines)
      && !name.isEmpty
      && !name.contains("  ")
      && name.unicodeScalars.count <= 64
      && name.utf8.count <= 256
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
    rememberFormerRelays(
      changedBy: snapshot.groups.map { ($0.groupID, $0.relayURL) })
    if coreGroups != snapshot.groups {
      coreGroups = snapshot.groups
      groups = coreGroups.map(ChatGroup.init)
    }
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
    reconfigureRelays(snapshot: refreshed)
    return output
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
    // Saved first: once the core drops the item, nothing else says a relay has
    // the message.
    guard markTakenByRelay(itemID) else { return false }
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

  /// Each acknowledgement is its own command. A peer can send one application
  /// id twice, and its event then comes back under the id already acknowledged.
  func acknowledgeCoreEvents(_ eventIDs: [String]) throws -> PigeonCoreSnapshot {
    guard !isIdentityMoveFrozen, let coreClient else { throw PlatformError.Unavailable }
    _ = try coreClient.execute(
      PigeonCoreCommand(
        id: "ack-events:\(UUID().uuidString.lowercased())",
        body: .acknowledgeEffects(
          PigeonAcknowledgeEffects(eventIDs: eventIDs))))
    let snapshot = try coreClient.stateSnapshot()
    applyCoreSnapshot(snapshot)
    return snapshot
  }
}
