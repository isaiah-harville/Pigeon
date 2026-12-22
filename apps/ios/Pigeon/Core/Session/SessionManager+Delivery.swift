import Foundation
import PigeonClientSDK

extension SessionManager {

  func restoreLoadedState(_ loaded: SessionPersistence.Loaded) {
    contacts = loaded.contacts
    conversationStore.load(loaded.conversations)
    groupConversations = loaded.groupConversations
    ephemeralContactIDs = loaded.ephemeralContactIDs
    localChatIDs = loaded.localChatIDs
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
    isPersistenceHealthy = true
    announcedWhileLocked = false
  }

  /// Sends `message` again under its own id, so a contact who already has it
  /// keeps one copy. A copy the engine still holds is only waiting.
  func resend(_ message: ChatMessage, to contact: Contact) {
    guard let contact = contacts.first(where: { $0.id == contact.id }),
      let current = conversationStore.message(id: message.id, for: contact.id),
      current.mine, let delivery = current.delivery, delivery != .delivered,
      !current.deletedForEveryone, let attachments = try? current.attachments.forEngine(),
      engine != nil, !isIdentityMoveFrozen, isPersistenceHealthy
    else { return }
    note(.manualRetry)
    conversationStore.markResending(messageID: current.id, contactID: contact.id, now: Date())
    armDeliveryDeadline(messageID: current.id, contactID: contact.id)
    if current.event == nil {
      command { engine in
        try engine.resend(
          memberId: contact.id.hexEncoded, messageId: current.id.uuidString,
          sentAtMs: current.date.unixMilliseconds, text: current.text, attachments: attachments,
          linkPreview: current.linkPreview?.forEngine, replyQuote: current.replySnippet)
      }
    } else {
      transmit(current, to: contact)
    }
    persist()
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

  /// Until the contact's app answers, the engine holds their messages, which
  /// can take days and is not a failure.
  private func waitsForChat(_ contactID: Data) -> Bool {
    engine != nil && contacts.first { $0.id == contactID }?.hasOpenChat == false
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
    guard persistence.isAttached, isPersistenceHealthy else { return false }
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
      localChatIDs: localChatIDs,
      activeConversationIDs: activeConversationIDs,
      blockedContacts: blockedContacts,
      myName: myName,
      conversationSettings: conversationSettings)
  }
}
