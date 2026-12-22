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
    guard active, isUnlocked, !isIdentityMoveFrozen else { return }
    // Keys a locked phone could not read are readable again.
    command { try $0.keysAvailable() }
    preloadGroupSigningKeys()
    drainMailboxSpool()
    readActiveConversation()
    reconnectRelays()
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
      RelaySettings.droppedRelays = DroppedRelays()
      isPersistenceHealthy = false
    } catch CleanSlateError.wipeFailed {
      // A multi-file deletion can fail after removing only part of the store.
      // Keep the live graph offline so stale in-memory state cannot be written
      // over or used against that ambiguous state; a retry completes it.
      isPersistenceHealthy = false
      throw CleanSlateError.wipeFailed
    } catch {
      // The data is gone but the identity replacement failed atomically. Keep
      // the old manager offline; the app rebuilds an empty service graph.
      isPersistenceHealthy = false
      throw error
    }
  }

  func refreshChats() async {
    note(.refreshingChats)
    recheckIncompatibleRelays()
    reconnectRelays()
    drainMailboxSpool()
    expireStaleDeliveries(now: Date())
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
    if let preferred = contacts.first(where: { $0.id == contactID })?.preferredRelayURL?.host {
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
    contacts.first { $0.id == contact.id }?.verifiedInPerson ?? contact.verifiedInPerson
  }

  /// Call only from a deliberate user action; trust never changes silently.
  func markVerifiedInPerson(_ contact: Contact) {
    guard let index = contacts.firstIndex(where: { $0.id == contact.id }) else { return }
    contacts[index].verifiedInPerson = true
    persist()
    command { try $0.markVerified(memberId: contact.id.hexEncoded) }
  }

  func groupMemberName(_ member: Data) -> String {
    if member == myID { return "You" }
    return contacts.first { $0.id == member }?.displayName
      ?? blockedContacts.first { $0.id == member }?.displayName
      ?? "Member \(member.prefix(3).hexEncoded)"
  }

  /// Who a group invite request is from.
  func joinRequester(_ memberID: String) -> (contact: Contact?, safetyNumber: String) {
    let member = Data(hexEncoded: memberID)
    return (contacts.first { $0.id == member }, safetyNumber(withMember: member))
  }

  func setMyName(_ name: String) {
    myName = DisplayName.sanitize(name)
    persist()
    command { try $0.setName(name: myName) }
  }

  func renameContact(_ contact: Contact, to name: String) {
    guard let index = contacts.firstIndex(where: { $0.id == contact.id }) else { return }
    let name = DisplayName.sanitize(name)
    contacts[index].displayName = name
    persist()
    command { try $0.renameContact(memberId: contact.id.hexEncoded, name: name) }
  }

  func preferredRelay(for contact: Contact) -> URL? {
    contacts.first { $0.id == contact.id }?.preferredRelayURL
  }

  func advertisedRelays(for contact: Contact) -> [URL] {
    contacts.first { $0.id == contact.id }?.relayURLs ?? []
  }

  func setPreferredRelay(_ url: URL?, for contact: Contact) {
    guard let index = contacts.firstIndex(where: { $0.id == contact.id }) else { return }
    let taken = command { engine in
      try engine.setPreferredRelay(memberId: contact.id.hexEncoded, relay: url?.absoluteString)
    }
    guard taken else { return }
    contacts[index].preferredRelayURL = url
    persist()
  }

  var incomingMessageRequests: [Contact] {
    contacts.filter { $0.requestState == .incoming }
  }

  func canSendMessage(to contact: Contact) -> Bool {
    guard !isIdentityMoveFrozen else { return false }
    guard let current = contacts.first(where: { $0.id == contact.id }) else { return false }
    switch current.requestState {
    case .none: return true
    case .incoming: return false
    case .outgoing: return !current.introductionSent
    }
  }

  func acceptMessageRequest(from contact: Contact) {
    guard let index = contacts.firstIndex(where: { $0.id == contact.id }),
      contacts[index].requestState == .incoming
    else { return }
    var acceptance: String?
    command { acceptance = try $0.acceptRequest(memberId: contact.id.hexEncoded) }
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
    guard let index = contacts.firstIndex(where: { $0.id == contactID }),
      contacts[index].requestState == .outgoing
    else { return }
    contacts[index].requestState = .none
  }

  func blockContact(_ contact: Contact) {
    blockMember(id: contact.id, displayName: contact.displayName)
  }

  func unblockContact(id: Data) {
    guard blockedContactIDs.contains(id) else { return }
    guard command({ try $0.unblock(memberId: id.hexEncoded) }) else { return }
    blockedContacts.removeAll { $0.id == id }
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
    conversationStore.clear(contactID: contact.id)
    activeConversationIDs.remove(contact.id)
    conversationSettings.remove(.direct(contact.id))
    if persist() { pruneMedia() }
  }

  /// Returns false when the engine or history could not forget them. Removing
  /// them again finishes what a crash cut short.
  @discardableResult
  func removeContact(_ contact: Contact) -> Bool {
    guard engineForgets({ try $0.removeContact(memberId: contact.id.hexEncoded) }) else {
      return false
    }
    conversationStore.clear(contactID: contact.id)
    activeConversationIDs.remove(contact.id)
    contacts.removeAll { $0.id == contact.id }
    conversationSettings.remove(.direct(contact.id))
    guard persist() else { return false }
    pruneMedia()
    return true
  }

  func messages(with contact: Contact) -> [ChatMessage] {
    conversationStore.messages(for: contact.id)
  }

  func lastMessage(with contact: Contact) -> ChatMessage? {
    conversationStore.lastNonSystem(for: contact.id)
  }

  func safetyNumber(with contact: Contact) -> String { safetyNumber(withMember: contact.id) }

  private func safetyNumber(withMember memberID: Data?) -> String {
    guard let myMemberID, let memberID,
      let number = try? SafetyNumber.compute(localMemberID: myMemberID, remoteMemberID: memberID)
    else { return "—" }
    return number
  }
}
