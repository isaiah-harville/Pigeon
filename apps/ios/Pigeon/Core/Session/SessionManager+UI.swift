import Foundation
import PigeonClientSDK
import PigeonFFI

extension SessionManager {
  /// This device's member id. Empty, which names nobody, if the root key is
  /// not one.
  var myID: Data { myMemberID ?? Data() }
  var banner: InAppBanner? { presenter.banner }
  var isAppActive: Bool { presenter.isAppActive }

  func setAppActive(_ active: Bool) {
    presenter.setAppActive(active)
    keepSending()
    guard active, isUnlocked, !isIdentityMoveFrozen else { return }
    command { try $0.keysAvailable() }
    preloadGroupSigningKeys()
    drainMailboxSpool()
    readActiveConversation()
    reconnectRelays()
    cloudHistory?.resume()
  }
  func dismissBanner() { presenter.dismissBanner() }

  var blockedContactIDs: Set<Data> { Set(blockedContacts.map(\.id)) }

  var connectivityEnabled: Bool { ConnectivitySettings.isEnabled }

  func setConnectivityEnabled(_ enabled: Bool) {
    ConnectivitySettings.setEnabled(enabled)
    applyConnectivity()
  }

  func prepareCleanSlate(
    identitySeed: Data,
    replaceVault: () throws -> Void
  ) async throws {
    guard isUnlocked else { throw CleanSlateError.wipeFailed }
    attachmentTransfers.cancelAll()
    await endEngineForReset()
    do {
      try CleanSlateExecutor.run(
        wipe: { eraseEverything() },
        rotateIdentity: {
          CoreCheckpointStore.clearCheckpointEvidence()
          try CoreIdentityProvider.deleteStoredScopedKeys()
          try identity.replaceIdentity(with: identitySeed)
        },
        rotateVault: replaceVault)
      RelaySettings.forgetDroppedRelays()
      isPersistenceHealthy = false
    } catch CleanSlateError.wipeFailed {
      isPersistenceHealthy = false
      throw CleanSlateError.wipeFailed
    } catch {
      isPersistenceHealthy = false
      throw error
    }
  }

  func refreshChats() async {
    note(.refreshingChats)
    recheckIncompatibleRelays()
    reconnectRelays()
    drainMailboxSpool()
    expireStaleDeliveries(now: clock())
    try? await Task.sleep(for: .milliseconds(350))
    absorbEngineEvents()
  }

  var hasRelay: Bool { !relayURLs.isEmpty }

  func deliveryProblem(with contact: Contact) -> ChatDeliveryProblem? {
    if !connectivityEnabled { return .connectivityOff }
    if advertisedRelays(for: contact).isEmpty { return .contactHasNoRelay }
    if !hasRelay { return .noRelayOfMine }
    return nil
  }

  func relayHost(for contactID: Data) -> String? {
    if let preferred = knownContact(contactID)?.preferredRelayURL?.host {
      return preferred
    }
    return relayHosts.first ?? RelaySettings.urls().first?.host
  }

  func outboundChannel(for contact: Contact) -> TransportChannel? {
    relayHost(for: contact.id).map { .relay(host: $0) }
  }

  var relayEntries: [RelayEntry] { RelaySettings.entries() }

  var pushEnabled: Bool { RelaySettings.pushEnabled }

  func setPushEnabled(_ enabled: Bool) {
    RelaySettings.pushEnabled = enabled
    #if os(iOS)
      if enabled {
        RemoteNotificationManager.shared.enable()
      } else {
        RemoteNotificationManager.shared.disable()
      }
    #endif
  }

  /// This device's version 4 card. A card holds at most four relays and a
  /// 64-byte name, so both are trimmed to fit.
  var myCard: ContactCard? {
    var name = myName
    while name.utf8.count > 64 { name.removeLast() }
    let card = try? PigeonContactCard(
      rootPublicKey: identity.publicKey, name: name,
      relayURLs: relayURLs.prefix(4).map(\.absoluteString))
    return card.map(ContactCard.init(card:))
  }

  var myMemberID: Data? {
    let rootKey = identity.publicKey
    if let cachedMemberID, cachedMemberID.rootKey == rootKey { return cachedMemberID.id }
    guard let id = MemberID.of(rootKey: rootKey) else { return nil }
    cachedMemberID = (rootKey, id)
    return id
  }

  func isVerifiedInPerson(_ contact: Contact) -> Bool {
    knownContact(contact.id)?.verifiedInPerson ?? contact.verifiedInPerson
  }

  /// Call only from a deliberate user action; trust never changes silently.
  func markVerifiedInPerson(_ contact: Contact, device: Data) {
    guard let index = contactIndex(contact.id) else { return }
    if contacts[index].id.isPersonID {
      guard command({ try $0.markVerified(memberId: device.hexEncoded) }) else { return }
      absorbEngineEvents()
      return
    }
    contacts[index].verifiedInPerson = true
    persist()
    command { try $0.markVerified(memberId: device.hexEncoded) }
  }

  func groupMemberName(_ member: Data) -> String {
    if isMine(member) { return "You" }
    return knownContact(member)?.displayName
      ?? blockedContacts.first { $0.includes(member) }?.displayName
      ?? restoredName(of: member)
  }

  /// Who a group invite request is from.
  func joinRequester(_ memberID: String) -> (contact: Contact?, safetyNumber: String) {
    let member = Data(hexEncoded: memberID)
    return (member.flatMap(knownContact), safetyNumber(withMember: member))
  }

  func setMyName(_ name: String) {
    myName = DisplayName.sanitize(name)
    persist()
    command { try $0.setName(name: myName) }
  }

  func renameContact(_ contact: Contact, to name: String) {
    guard let index = contactIndex(contact.id) else { return }
    let name = DisplayName.sanitize(name)
    contacts[index].displayName = name
    persist()
    _ = commandEachDevice(of: contacts[index].id) { engine, device in
      try engine.renameContact(memberId: device.memberId, name: name)
    }
  }

  func preferredRelay(for contact: Contact) -> URL? {
    knownContact(contact.id)?.preferredRelayURL
  }

  func advertisedRelays(for contact: Contact) -> [URL] {
    knownContact(contact.id)?.relayURLs ?? []
  }

  func setPreferredRelay(_ url: URL?, for contact: Contact) {
    guard let index = contactIndex(contact.id) else { return }
    let relay = url?.absoluteString
    let taken = commandEachDevice(of: contacts[index].id) { engine, device in
      try engine.setPreferredRelay(
        memberId: device.memberId, relay: relay.flatMap { device.relays.contains($0) ? $0 : nil })
    }
    guard taken else { return }
    contacts[index].preferredRelayURL = url
    persist()
  }

  var incomingMessageRequests: [Contact] {
    contacts.filter { $0.requestState == .incoming }
  }

  func canSendMessage(to contact: Contact) -> Bool {
    guard !isIdentityMoveFrozen, let current = knownContact(contact.id), !isMine(current.id)
    else { return false }
    switch current.requestState {
    case .none: return true
    case .incoming: return false
    case .outgoing: return !current.introductionSent
    }
  }

  func acceptMessageRequest(from contact: Contact) {
    guard let index = contactIndex(contact.id),
      contacts[index].requestState == .incoming
    else { return }
    var acceptance: String?
    _ = commandEachDevice(of: contacts[index].id) { engine, device in
      guard device.relationship == .incomingRequest else { return }
      let accepted = try engine.acceptRequest(memberId: device.memberId)
      acceptance = acceptance ?? accepted
    }
    guard let acceptance else { return }
    contacts[index].requestState = .none
    var accepted = ChatMessage(
      mine: true, text: "Message request accepted", pending: true)
    if let id = UUID(uuidString: acceptance) { accepted.id = id }
    accepted.system = true
    accepted.event = .contactAccepted
    accepted.transport = outboundChannel(for: contact)
    guard record(accepted, for: contact.id) else { return }
    armDeliveryDeadline(messageID: accepted.id, contactID: contact.id)
  }

  func acceptOutgoingRequest(from contactID: Data) {
    guard let index = contactIndex(contactID),
      contacts[index].requestState == .outgoing
    else { return }
    contacts[index].requestState = .none
  }

  func blockContact(_ contact: Contact) {
    blockMember(id: contact.id, displayName: contact.displayName)
  }

  func unblockContact(id: Data) {
    guard let blocked = blockedContacts.first(where: { $0.includes(id) }),
      command({ try $0.unblock(memberId: blocked.id.hexEncoded) })
    else { return }
    blockedContacts.removeAll { $0.id == blocked.id }
    persist()
  }

  var chatContacts: [Contact] {
    contacts
      .filter { $0.requestState != .incoming && activeConversationIDs.contains($0.id) }
      .sorted { lhs, rhs in
        let lhsDate = lastMessage(with: lhs)?.date ?? .distantFuture
        let rhsDate = lastMessage(with: rhs)?.date ?? .distantFuture
        return lhsDate > rhsDate
      }
  }

  func hasConversation(_ contact: Contact) -> Bool {
    activeConversationIDs.contains(contact.id)
  }

  func startConversation(with contact: Contact) {
    guard !activeConversationIDs.contains(contact.id) else { return }
    activeConversationIDs.insert(contact.id)
    persist()
  }

  func deleteConversation(with contact: Contact) {
    let contact = knownContact(contact.id) ?? contact
    guard clearMessages(in: .direct(contact.id)) else { return }
    conversationStore.clear(contactID: contact.id)
    activeConversationIDs.remove(contact.id)
    conversationSettings.remove(.direct(contact.id))
    if persist() { pruneMedia() }
  }

  /// Returns false when the engine or history could not forget them. Removing
  /// them again finishes what a crash cut short.
  @discardableResult
  func removeContact(_ contact: Contact) -> Bool {
    let contact = knownContact(contact.id) ?? contact
    guard engineForgets({ try Self.remove(contact.id, from: $0) }) else {
      return false
    }
    guard clearMessages(in: .direct(contact.id)) else { return false }
    conversationStore.clear(contactID: contact.id)
    activeConversationIDs.remove(contact.id)
    contacts.removeAll { $0.id == contact.id }
    conversationSettings.remove(.direct(contact.id))
    guard persist() else { return false }
    pruneMedia()
    return true
  }

  private static func remove(_ id: Data, from engine: any MessagingClientProtocol) throws {
    if id.isPersonID {
      try engine.removePerson(personId: id.hexEncoded)
    } else {
      try engine.removeContact(memberId: id.hexEncoded)
    }
  }

  func messages(with contact: Contact) -> [ChatMessage] {
    conversationStore.messages(for: contact.id)
  }

  func lastMessage(with contact: Contact) -> ChatMessage? {
    conversationStore.lastNonSystem(for: contact.id)
  }

  func safetyNumber(with contact: Contact) -> String { safetyNumber(withMember: contact.id) }

  func safetyNumber(withMember memberID: Data?) -> String {
    guard let myMemberID, let memberID,
      let number = try? SafetyNumber.compute(localMemberID: myMemberID, remoteMemberID: memberID)
    else { return "—" }
    return number
  }
}
