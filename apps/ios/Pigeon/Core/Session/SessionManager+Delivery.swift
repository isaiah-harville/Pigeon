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
    ownDevices = loaded.ownDevices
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
    guard let contact = knownContact(contact.id),
      let current = conversationStore.message(id: message.id, for: contact.id),
      canResend(current, to: contact), !current.deletedForEveryone,
      let attachments = try? current.attachments.forEngine(),
      engine != nil, !isIdentityMoveFrozen, isPersistenceHealthy
    else { return }
    note(.manualRetry)
    conversationStore.markResending(messageID: current.id, contactID: contact.id, now: Date())
    armDeliveryDeadline(messageID: current.id, contactID: contact.id)
    let isUnsent =
      current.kept == nil
      && conversationStore.isSaved(messageID: current.id, contactID: contact.id)
    if current.event == nil, !isUnsent {
      command { try handAgain(current, attachments: attachments, to: contact, through: $0) }
    } else {
      transmit(current, to: contact)
    }
    persist()
  }

  /// Only a text can go out again without being recorded, so a notice from an
  /// ephemeral time that has ended stays unsent. The user's other devices would
  /// record a text as well.
  func canResend(_ message: ChatMessage, to contact: Contact) -> Bool {
    message.mine && isSentHere(message)
      && message.delivery.map { $0 != .delivered } == true
      && (!staysOutOfHistory(message, with: contact)
        || message.event == nil && otherOwnDevices.isEmpty)
  }

  func setDelivery(_ status: DeliveryStatus, messageID: UUID, contactID: Data) {
    conversationStore.setDelivery(status, messageID: messageID, contactID: contactID)
  }

  static let deliveryConfidenceWindow: TimeInterval = 30

  /// Bounds only the local resend queue. The relay keeps deposited copies, so a
  /// peer offline for days still receives the message.
  static let deliveryRetentionWindow: TimeInterval = 7 * 24 * 60 * 60

  func expireStaleDeliveries(now: Date) {
    let hasExpired = conversationStore.expireStale(
      retention: Self.deliveryRetentionWindow, now: now, where: isSentHere)
    if hasExpired {
      persist()
    }
  }

  /// Until the contact's app answers, the engine holds their messages, which
  /// can take days and is not a failure.
  private func waitsForChat(_ contactID: Data) -> Bool {
    engine != nil && knownContact(contactID)?.hasOpenChat == false
  }

  func armDeliveryDeadline(messageID: UUID, contactID: Data) {
    Task { [weak self] in
      try? await Task.sleep(for: .seconds(Self.deliveryConfidenceWindow))
      guard self?.waitsForChat(contactID) == false else { return }
      guard let self else { return }
      self.conversationStore.failIfStillSending(
        messageID: messageID, contactID: self.currentChatID(contactID))
      self.persist()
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
    persist()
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
}
