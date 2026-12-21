import Foundation
import PigeonFFI

extension SessionManager {

  func restoreLoadedState(_ loaded: SessionPersistence.Loaded) {
    contacts = loaded.contacts
    conversationStore.load(loaded.conversations)
    groupConversations = loaded.groupConversations
    ephemeralContactIDs = loaded.ephemeralContactIDs
    bluetoothChatIDs = loaded.bluetoothChatIDs
    activeConversationIDs = loaded.activeConversationIDs
    blockedContacts = loaded.blockedContacts
    myName = loaded.myName
    if let settings = loaded.conversationSettings {
      conversationSettings = settings
    } else {
      conversationSettings = ConversationSettingsBook()
      conversationSettings.seedReadMarkers(latestIncoming: latestIncomingDates())
    }
    if loaded.droppedLegacyContactCount > 0 { note(.legacyContactsDropped) }
    markUnlockedAfterRestore()
    isPersistenceHealthy = true
    lockedInbox.reset()
  }

  /// Runs only on connectivity events, never on a timer, so a peer that stays
  /// offline does not make us re-encrypt on a cadence and outrun the ratchet's
  /// skip limit.
  func flushOnConnectivity() {
    guard isUnlocked, !isIdentityMoveFrozen else { return }
    drainMailboxSpool()
    expireStaleDeliveries(now: Date())
    for contact in contacts where canUseCorePairwise(with: contact) {
      sendPending(to: contact)
    }
  }

  /// The unlock prompt is content-free and fires once per locked session.
  func bufferWhileLocked(_ data: Data, channel: TransportChannel) {
    if lockedInbox.buffer(data, channel: channel) { presenter.notifyLocal() }
  }

  /// Returns whether anything was buffered, so the caller can re-pull the relay
  /// copies left unacked while locked.
  @discardableResult
  func drainLockedInbox() -> Bool {
    let buffered = lockedInbox.drain()
    for entry in buffered { _ = handleInbound(entry.data, channel: entry.channel) }
    return !buffered.isEmpty
  }

  func sendPending(to contact: Contact) {
    guard canUseCorePairwise(with: contact) else { return }
    if let snapshot = try? coreClient?.stateSnapshot() {
      let mailboxAddress = contact.mailboxAddress
      let contactItemIDs = snapshot.pendingOutbound
        .filter { $0.kind == .pairwise && $0.destination == mailboxAddress }
        .map(\.id)
      meshedPairwiseOutboundIDs.subtract(contactItemIDs)
      fanOutPairwiseMesh(snapshot: snapshot)
      reconfigurePairwiseRelay(snapshot: snapshot)
    }
  }

  /// Sends `message` again under its own id, so a contact who already has it
  /// keeps one copy. A copy the core still holds is only pushed out again.
  func resend(_ message: ChatMessage, to contact: Contact) {
    guard !isIdentityMoveFrozen, isPersistenceHealthy,
      let contact = contacts.first(where: { $0.id == contact.id }),
      let current = conversationStore.message(id: message.id, for: contact.id),
      current.mine, let delivery = current.delivery, delivery != .delivered,
      !current.deletedForEveryone, (try? current.attachments.pointers()) != nil,
      let snapshot = try? coreClient?.stateSnapshot()
    else { return }
    note(.manualRetry)
    conversationStore.markResending(messageID: current.id, contactID: contact.id, now: Date())
    armDeliveryDeadline(messageID: current.id, contactID: contact.id)
    if snapshot.pendingOutbound.contains(where: { $0.id == current.id.uuidString }) {
      sendPending(to: contact)
    } else if snapshot.pairwiseContacts.first(where: { $0.memberID == contact.id })?
      .established == true
    {
      sendAgain(current, to: contact)
    } else {
      // With no chat yet the core may be holding the message for it. The first
      // command's id makes this a no-op then, and a first send otherwise.
      transmit(current, to: contact)
    }
    persist()
  }

  private func sendAgain(_ message: ChatMessage, to contact: Contact) {
    do {
      // The core allows one introduction until the request is answered; setting
      // the same relationship again allows it once more.
      if contact.requestState == .outgoing {
        try setCorePairwiseRelationship(.outgoingRequest, for: contact.id)
      }
    } catch {
      return
    }
    let attempt = UUID().uuidString.lowercased()
    transmit(
      message, to: contact,
      commandID: "resend-direct:\(message.id.uuidString.lowercased()):\(attempt)")
  }

  func setDelivery(_ status: DeliveryStatus, messageID: UUID, contactID: Data) {
    conversationStore.setDelivery(status, messageID: messageID, contactID: contactID)
  }

  static let deliveryConfidenceWindow: TimeInterval = 30

  /// Bounds only the local resend queue. The relay keeps deposited copies, so a
  /// peer offline for days still receives the message.
  static let deliveryRetentionWindow: TimeInterval = 7 * 24 * 60 * 60

  func expireStaleDeliveries(now: Date) {
    if conversationStore.expireStale(retention: Self.deliveryRetentionWindow, now: now) {
      persist()
    }
  }

  /// A 1:1 item's id is its message's id. Returns false when the new status
  /// could not be saved.
  func markTakenByRelay(_ itemID: String) -> Bool {
    guard let id = UUID(uuidString: itemID),
      let contactID = conversationStore.contactID(awaitingRelay: id)
    else { return true }
    setDelivery(.sent, messageID: id, contactID: contactID)
    return persist()
  }

  /// Until the contact's app answers, the core holds their messages, which can
  /// take days and is not a failure.
  private func waitsForChat(_ contactID: Data) -> Bool {
    guard let state = try? coreClient?.stateSnapshot().pairwiseContacts else { return false }
    return state.contains { $0.memberID == contactID && !$0.established }
  }

  func armDeliveryDeadline(messageID: UUID, contactID: Data) {
    Task { [weak self] in
      try? await Task.sleep(for: .seconds(Self.deliveryConfidenceWindow))
      guard self?.waitsForChat(contactID) == false else { return }
      self?.conversationStore.failIfStillSending(messageID: messageID, contactID: contactID)
      self?.persist()
    }
  }

  func reconcileDeliveryStatuses(now: Date) {
    let window = Self.deliveryConfidenceWindow
    for contact in contacts where !waitsForChat(contact.id) {
      for message in conversationStore.pending(for: contact.id) where message.delivery == .sending {
        if message.delivery?.timedOut(
          age: now.timeIntervalSince(message.lastSentAt), window: window)
          == true
        {
          setDelivery(.failed, messageID: message.id, contactID: contact.id)
        } else {
          armDeliveryDeadline(messageID: message.id, contactID: contact.id)
        }
      }
    }
  }

  func setTransport(_ channel: TransportChannel?, messageID: UUID, contactID: Data) {
    conversationStore.setTransport(channel, messageID: messageID, contactID: contactID)
  }

  func note(_ event: DiagnosticEvent) {
    DiagnosticLog.record(event, in: &log, limit: 200)
  }

  @discardableResult
  func record(_ message: ChatMessage, for contactID: Data) -> Bool {
    activeConversationIDs.insert(contactID)
    conversationStore.record(
      message, for: contactID, ephemeral: ephemeralContactIDs.contains(contactID))
    return persist()
  }

  @discardableResult
  func persist() -> Bool {
    guard isUnlocked, isPersistenceHealthy else { return false }
    return recordSaveOutcome(persistence.save(snapshot()))
  }

  /// A save that does not land leaves the sealed state behind the live one, so
  /// it must not pass silently. Warns once per run of failures.
  private func recordSaveOutcome(_ saved: Bool) -> Bool {
    if saved {
      didWarnAboutSaveFailure = false
      return true
    }
    isPersistenceHealthy = false
    if !didWarnAboutSaveFailure {
      didWarnAboutSaveFailure = true
      note(.persistenceFailed)
    }
    return false
  }

  private func snapshot() -> SessionPersistence.Snapshot {
    SessionPersistence.Snapshot(
      contacts: contacts,
      conversations: conversationStore.persistedConversations,
      groupConversations: groupConversations,
      ephemeralContactIDs: ephemeralContactIDs,
      bluetoothChatIDs: bluetoothChatIDs,
      activeConversationIDs: activeConversationIDs,
      blockedContacts: blockedContacts,
      myName: myName,
      conversationSettings: conversationSettings)
  }
}
