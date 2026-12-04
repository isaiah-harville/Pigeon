import Foundation
import PigeonFFI

extension SessionManager {
  /// This device's ML-DSA-65 root public key, which names it in groups.
  var myID: Data { identity.publicKey }
  var banner: InAppBanner? { presenter.banner }
  var isAppActive: Bool { presenter.isAppActive }

  func setAppActive(_ active: Bool) {
    presenter.setAppActive(active)
    if isIdentityMoveFrozen {
      groupInviteRelay.disconnect()
      return
    }
    if active {
      if isUnlocked {
        do {
          try refreshGroupInvites()
        } catch {
          isPersistenceHealthy = false
          note(.persistenceFailed)
        }
      }
    }
    if active {
      preloadGroupSigningKeys()
      drainMailboxSpool()
    }
    if active, let snapshot = try? coreClient?.stateSnapshot() {
      // Resume from durable inbox cursors after iOS may have suspended sockets.
      groupInviteRelay.disconnect()
      reconfigureGroupInviteRelay(snapshot: snapshot)
    } else if !active {
      groupInviteRelay.disconnect()
    }
  }
  func dismissBanner() { presenter.dismissBanner() }

  var blockedContactIDs: Set<Data> { Set(blockedContacts.map(\.id)) }

  func setRelayEntries(_ entries: [RelayEntry]) {
    RelaySettings.setEntries(entries)
    let configured = RelaySettings.urls()
    relayURLs = RelayTransport.advertisedRelays(
      configured: configured, excluding: relay?.incompatibleRelayURLs ?? [])
    relay?.reconfigure(configured)
    publishSpoolConfiguration()
  }

  var status: TransportStatus { mesh.status }
  var connectedPeerCount: Int { mesh.connectedPeerCount }

  var relayLinkState: RelayTransport.LinkState { relay?.linkState ?? .disabled }
  var relayUnconfirmedDepositCount: Int { relay?.unconfirmedDepositCount ?? 0 }

  var relayHosts: [String] { relay?.onlineRelayHosts ?? [] }
  var incompatibleRelayURLs: Set<URL> { relay?.incompatibleRelayURLs ?? [] }

  var relayEligibleContactIDs: [Data] {
    contacts.filter { $0.requestState != .incoming }.map(\.id)
  }

  func relayEligibleContact(_ id: Data) -> Contact? {
    contacts.first { $0.id == id && $0.requestState != .incoming }
  }

  var connectivityEnabled: Bool { ConnectivitySettings.isEnabled }

  func setConnectivityEnabled(_ enabled: Bool) {
    ConnectivitySettings.setEnabled(enabled)
    mesh.setConnectivityEnabled(enabled)
    if enabled {
      flushOnConnectivity()
      if let snapshot = try? coreClient?.stateSnapshot() {
        reconfigureGroupInviteRelay(snapshot: snapshot)
      }
    } else {
      groupInviteRelay.disconnect()
    }
    publishSpoolConfiguration()
  }

  func prepareCleanSlate(
    identitySeed: Data,
    replaceVault: () throws -> Void
  ) async throws {
    guard isUnlocked else { throw CleanSlateError.wipeFailed }
    await relay?.unregisterPushForCleanSlate()
    mesh.setConnectivityEnabled(false)
    groupInviteRelay.disconnect()
    do {
      try CleanSlateExecutor.run(
        wipe: { persistence.wipeAll() },
        rotateIdentity: {
          CoreCheckpointStore.clearCheckpointEvidence()
          try CoreIdentityProvider.deleteStoredScopedKeys()
          // Spooled envelopes are addressed to the identity being replaced, so
          // the new one can never decrypt them. The extension acked each to its
          // relay only after spooling it, so the relay holds no copy and these
          // are dropped on purpose.
          try MailboxSpool.shared?.removeAll()
          try identity.replaceIdentity(with: identitySeed)
        },
        rotateVault: replaceVault)
      isPersistenceHealthy = false
    } catch CleanSlateError.wipeFailed {
      // A multi-file deletion can fail after removing only part of the store.
      // Keep the live graph offline so stale in-memory ratchets cannot rewrite
      // or communicate against that ambiguous state; a retry completes it.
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
    mesh.refreshConnections()
    flushOnConnectivity()
    try? await Task.sleep(for: .milliseconds(350))
    flushOnConnectivity()
  }

  var hasRelay: Bool { !relayURLs.isEmpty }

  func usesBluetooth(_ contact: Contact) -> Bool {
    bluetoothChatIDs.contains(contact.id) || !hasRelay
  }

  func chosenLinkReachable(for contact: Contact) -> Bool {
    if usesBluetooth(contact) { return connectedPeerCount > 0 }
    return relay?.canReach(recipientRelays: advertisedRelays(for: contact)) ?? false
  }

  func relayHost(for contactID: Data) -> String? {
    if let preferred = contacts.first(where: { $0.id == contactID })?.preferredRelayURL?.host {
      return preferred
    }
    return relayHosts.first ?? RelaySettings.urls().first?.host
  }

  func outboundChannel(for contact: Contact) -> TransportChannel? {
    if usesBluetooth(contact) { return .bluetooth }
    return relayHost(for: contact.id).map { .relay(host: $0) }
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

  /// Whether Pigeon may cold relaunch and authenticate to relays while the
  /// device is locked, backed by the identity key's Keychain accessibility. A
  /// session already running when the screen locks delivers either way.
  var backgroundDeliveryEnabled: Bool { BackgroundDelivery.isEnabled }

  /// Rewriting the identity keys' Keychain accessibility requires the device to
  /// be unlocked.
  @discardableResult
  func setBackgroundDeliveryEnabled(_ enabled: Bool) -> Bool {
    let accessibility: KeychainAccessibility = enabled ? .afterFirstUnlock : .whenUnlocked
    do {
      try identity.applyKeychainAccessibility(accessibility)
      BackgroundDelivery.isEnabled = enabled
      SharedMailboxConfig.setBackgroundDeliveryEnabled(enabled)
      return true
    } catch {
      note(.backgroundSettingFailed)
      return false
    }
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
    try? memberId(rootPublicKey: identity.publicKey)
  }

  /// The relay mailbox chat envelopes for this device are addressed to.
  var myMailboxAddress: Data? {
    try? mailboxAddress(publicKey: identity.publicKey)
  }

  func isVerifiedInPerson(_ contact: Contact) -> Bool {
    contacts.first { $0.id == contact.id }?.verifiedInPerson ?? contact.verifiedInPerson
  }

  /// Call only from a deliberate user action; trust never changes silently.
  func markVerifiedInPerson(_ contact: Contact) {
    guard let index = contacts.firstIndex(where: { $0.id == contact.id }) else { return }
    contacts[index].verifiedInPerson = true
    persist()
  }

  func groupMemberName(_ identity: Data) -> String {
    if identity == myID { return "You" }
    return contacts.first { $0.rootIdentity == identity || $0.id == identity }?.displayName
      ?? "Member \(identity.prefix(3).hexEncoded)"
  }

  func setMyName(_ name: String) {
    myName = DisplayName.sanitize(name)
    persist()
  }

  func renameContact(_ contact: Contact, to name: String) {
    guard let index = contacts.firstIndex(where: { $0.id == contact.id }) else { return }
    contacts[index].displayName = DisplayName.sanitize(name)
    persist()
  }

  func preferredRelay(for contact: Contact) -> URL? {
    contacts.first { $0.id == contact.id }?.preferredRelayURL
  }

  func advertisedRelays(for contact: Contact) -> [URL] {
    contacts.first { $0.id == contact.id }?.relayURLs ?? []
  }

  func setPreferredRelay(_ url: URL?, for contact: Contact) {
    guard let index = contacts.firstIndex(where: { $0.id == contact.id }) else { return }
    contacts[index].preferredRelayURL = url
    persist()
    refreshRelay()
  }

  func retryDelivery(to contact: Contact) {
    for messageID in conversationStore.reviveExpired(contactID: contact.id) {
      armDeliveryDeadline(messageID: messageID, contactID: contact.id)
    }
    if canUseCorePairwise(with: contact) { sendPending(to: contact) }
    note(.manualRetry)
    persist()
  }

  var incomingMessageRequests: [Contact] {
    contacts.filter { $0.requestState == .incoming && $0.introductionReceived }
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
    do {
      try setCorePairwiseRelationship(.contact, for: contact.id)
    } catch {
      return
    }
    contacts[index].requestState = .none
    activeConversationIDs.insert(contact.id)
    var accepted = ChatMessage(
      mine: true, text: "Message request accepted", pending: true)
    accepted.system = true
    accepted.event = .contactAccepted
    guard record(accepted, for: contact.id) else { return }
    refreshRelay()
    armDeliveryDeadline(messageID: accepted.id, contactID: contact.id)
    if let current = contacts.first(where: { $0.id == contact.id }) {
      transmit(accepted, to: current)
    }
  }

  func acceptOutgoingRequest(from contactID: Data) {
    guard let index = contacts.firstIndex(where: { $0.id == contactID }),
      contacts[index].requestState == .outgoing
    else { return }
    contacts[index].requestState = .none
  }

  func blockContact(_ contact: Contact) {
    if !blockedContactIDs.contains(contact.id) {
      blockedContacts.append(BlockedContact(id: contact.id, displayName: contact.displayName))
    }
    blockCorePairwiseContact(contact.id)
    conversationStore.clear(contactID: contact.id)
    activeConversationIDs.remove(contact.id)
    ephemeralContactIDs.remove(contact.id)
    bluetoothChatIDs.remove(contact.id)
    contacts.removeAll { $0.id == contact.id }
    persist()
    refreshRelay()
  }

  func unblockContact(id: Data) {
    guard blockedContactIDs.contains(id) else { return }
    unblockCorePairwiseContact(id)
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
    persist()
  }

  func removeContact(_ contact: Contact) {
    removeCorePairwiseContact(contact.id)
    conversationStore.clear(contactID: contact.id)
    activeConversationIDs.remove(contact.id)
    contacts.removeAll { $0.id == contact.id }
    persist()
    refreshRelay()
  }

  func messages(with contact: Contact) -> [ChatMessage] {
    conversationStore.messages(for: contact.id)
  }

  func lastMessage(with contact: Contact) -> ChatMessage? {
    conversationStore.lastNonSystem(for: contact.id)
  }

  func safetyNumber(with contact: Contact) -> String {
    guard let myMemberID,
      let number = try? SafetyNumber.compute(localMemberID: myMemberID, remoteMemberID: contact.id)
    else { return "—" }
    return number
  }
}
