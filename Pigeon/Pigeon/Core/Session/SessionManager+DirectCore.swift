import CryptoKit
import Foundation
import PigeonFFI

extension SessionManager {
  static func screenshotNotice(mine: Bool, contactName: String) -> String {
    mine ? "You reported a screenshot" : "\(contactName) reported a screenshot"
  }

  /// Longest reply snippet we keep from a peer. The sender already truncates to
  /// a preview length, but a modified peer can send anything; clamp on receipt
  /// so a hostile snippet can't bloat storage or distort layout.
  private static let maxReplySnippet = 80

  static func clampSnippet(_ snippet: String) -> String {
    let oneLine = snippet.replacingOccurrences(of: "\n", with: " ")
    return oneLine.count > maxReplySnippet ? String(oneLine.prefix(maxReplySnippet)) : oneLine
  }

  func canUseCorePairwise(with _: Contact) -> Bool {
    coreClient != nil
  }

  static func sendCommandID(_ id: UUID) -> String {
    "send-direct:\(id.uuidString.lowercased())"
  }

  func transmitDirectCore(
    _ message: ChatMessage, to contact: Contact, commandID: String
  ) -> Bool {
    let body: PigeonDirectApplication.Body
    switch message.event {
    case .screenshot: body = .screenshotNotice
    case .contactAccepted: body = .contactAcceptance
    case .relayRecommendation:
      body = .relayRecommendation(urls: message.relayRecommendationURLs)
    case nil:
      guard let attachments = try? message.attachments.pointers() else { return false }
      body = .message(
        PigeonDirectMessage(
          text: message.text,
          senderTimestampMilliseconds: Int64(message.date.timeIntervalSince1970 * 1_000),
          replySnippet: message.replySnippet, linkPreview: message.linkPreview,
          attachments: attachments))
    }
    do {
      try sendDirectCoreApplication(
        body, id: message.id, commandID: commandID, to: contact)
      return true
    } catch {
      return false
    }
  }

  func absorbDirectCoreEvent(_ event: PigeonDirectApplicationReceivedEvent) throws {
    guard let contact = contactForDirectCoreEvent(event) else { return }
    if try applyDirectCoreApplication(event.application, from: contact) {
      try dropIfRefused {
        try enqueueDirectAcknowledgement(messageID: event.application.id, to: contact)
      }
    }
  }

  /// Runs a core command that a received event asks for. The core refuses some
  /// for good, such as a receipt to a contact it no longer has, and those are
  /// dropped. A failure of this device is thrown, so the event is retried.
  /// Returns whether the command ran.
  @discardableResult
  func dropIfRefused(_ command: () throws -> Void) throws -> Bool {
    do {
      try command()
      return true
    } catch {
      guard TransportMessageDisposition(pairwiseFailure: error) == .consumed else { throw error }
      return false
    }
  }

  /// Nil when the sender is not a contact and cannot become a request.
  private func contactForDirectCoreEvent(
    _ event: PigeonDirectApplicationReceivedEvent
  ) -> Contact? {
    if let index = contacts.firstIndex(where: { $0.id == event.senderMemberID }) {
      return contacts[index]
    }
    guard stagedIncomingRequestCount < Self.maximumIncomingRequests,
      let card = try? ContactCard(bytes: event.senderContactCard),
      card.memberID == event.senderMemberID
    else { return nil }
    let sanitized = DisplayName.sanitize(card.name)
    let contact = Contact(
      card: card.card,
      displayName: sanitized.isEmpty ? "Unnamed" : sanitized,
      relayURLs: card.relayURLs,
      verifiedInPerson: false,
      requestState: .incoming,
      requestCreatedAt: Date(),
      rootIdentity: event.senderIdentity.isEmpty ? nil : event.senderIdentity)
    contacts.append(contact)
    return contact
  }

  private func applyDirectCoreApplication(
    _ application: PigeonDirectApplication, from contact: Contact
  ) throws -> Bool {
    switch application.body {
    case .message(let value):
      try absorbDirectMessage(value, applicationID: application.id, from: contact)
      return true
    case .acknowledgement(let messageID):
      try absorbDirectAcknowledgement(messageID, from: contact)
      return false
    case .reaction(let messageID, let emoji):
      try absorbDirectReaction(messageID: messageID, emoji: emoji, from: contact)
      return true
    case .ephemeralState(let enabled):
      try absorbDirectEphemeralState(enabled, from: contact)
      return true
    case .transportState(let mode):
      try absorbDirectTransportState(mode, from: contact)
      return true
    case .screenshotNotice, .contactAcceptance, .relayRecommendation:
      try absorbDirectSystemApplication(application, from: contact)
      return true
    case .contactCardUpdate(let card, let issuedAt):
      return try absorbContactCardUpdate(card, issuedAt: issuedAt, from: contact)
    case .edit(let messageID, let text):
      try absorbDirectEdit(of: messageID, text: text, from: contact)
      return false
    case .deletion(let messageID):
      try absorbDirectDeletion(of: messageID, from: contact)
      return false
    case .readReceipt(let messageIDs):
      try absorbDirectReadReceipt(messageIDs, from: contact)
      return false
    case .typing(let isTyping):
      receiveTyping(isTyping, from: contact.id, in: .direct(contact.id))
      return false
    }
  }

  private func absorbDirectSystemApplication(
    _ application: PigeonDirectApplication, from contact: Contact
  ) throws {
    let text: String
    let kind: ChatSystemEvent
    let relayURLs: [String]
    switch application.body {
    case .screenshotNotice:
      text = Self.screenshotNotice(mine: false, contactName: contact.displayName)
      kind = .screenshot
      relayURLs = []
    case .contactAcceptance:
      acceptOutgoingRequest(from: contact.id)
      text = "Message request accepted"
      kind = .contactAccepted
      relayURLs = []
    case .relayRecommendation(let urls):
      text = "\(contact.displayName) shared a relay"
      kind = .relayRecommendation
      relayURLs = RelaySettings.sanitizeSharedRelayURLs(urls)
    default:
      return
    }
    try recordDirectSystemEvent(
      applicationID: application.id, text: text, kind: kind,
      relayURLs: relayURLs, from: contact)
  }

  @discardableResult
  func sendDirectCoreApplication(
    _ body: PigeonDirectApplication.Body,
    id: UUID,
    to contact: Contact
  ) throws -> PigeonCoreOutput {
    try sendDirectCoreApplication(
      body, id: id, commandID: Self.sendCommandID(id), to: contact)
  }

  @discardableResult
  private func sendDirectCoreApplication(
    _ body: PigeonDirectApplication.Body,
    id: UUID,
    commandID: String,
    to contact: Contact
  ) throws -> PigeonCoreOutput {
    guard let current = contacts.first(where: { $0.id == contact.id }) else {
      throw PlatformError.Unavailable
    }
    let senderContactCard: Data
    if current.requestState == .outgoing, case .message = body {
      guard let card = myCard else { throw PlatformError.Unavailable }
      senderContactCard = card.card.encoded
    } else {
      senderContactCard = Data()
    }
    return try executeCore(
      PigeonCoreCommand(
        id: commandID,
        body: .sendDirectApplication(
          PigeonSendDirectApplication(
            recipientMemberID: current.id,
            application: PigeonDirectApplication(id: id.uuidString, body: body),
            localOnly: usesBluetooth(current) || relay == nil,
            senderContactCard: senderContactCard))))
  }

  private func absorbDirectAcknowledgement(_ messageID: String, from contact: Contact) throws {
    guard !noteCardUpdateDelivered(messageID), let id = UUID(uuidString: messageID) else { return }
    conversationStore.setDelivery(.delivered, messageID: id, contactID: contact.id)
    guard persist() else { throw PlatformError.Unavailable }
  }

  private func absorbDirectReaction(
    messageID: String, emoji: String?, from contact: Contact
  ) throws {
    guard let id = UUID(uuidString: messageID) else { return }
    applyReaction(emoji.map { String($0.prefix(8)) }, messageID: id, from: contact)
    guard isPersistenceHealthy else { throw PlatformError.Unavailable }
  }

  private func absorbDirectEphemeralState(_ enabled: Bool, from contact: Contact) throws {
    guard contact.requestState == .none else { return }
    applyEphemeral(enabled, for: contact.id, announce: true)
    guard isPersistenceHealthy else { throw PlatformError.Unavailable }
  }

  private func absorbDirectTransportState(
    _ mode: PigeonDirectTransportMode, from contact: Contact
  ) throws {
    guard contact.requestState == .none else { return }
    switch mode {
    case .relay: applyTransport(useBluetooth: false, for: contact.id, announce: true)
    case .local: applyTransport(useBluetooth: true, for: contact.id, announce: true)
    case .unknown: return
    }
    guard isPersistenceHealthy else { throw PlatformError.Unavailable }
  }

  private func absorbDirectMessage(
    _ value: PigeonDirectMessage,
    applicationID: String,
    from contact: Contact
  ) throws {
    let id = directHistoryID(applicationID: applicationID, senderIdentity: contact.id)
    if !conversationStore.contains(messageID: id, for: contact.id) {
      if contact.requestState == .incoming,
        let index = contacts.firstIndex(where: { $0.id == contact.id })
      {
        contacts[index].introductionReceived = true
      }
      var message = ChatMessage(mine: false, text: value.text)
      message.id = id
      message.replySnippet = value.replySnippet.map(Self.clampSnippet)
      message.linkPreview = value.linkPreview?.cleanedForDisplay
      message.attachments = value.attachments.map(MessageAttachment.init(received:))
      let sentAt = Date(timeIntervalSince1970: Double(value.senderTimestampMilliseconds) / 1_000)
      message.sentAt = min(sentAt, message.date)
      guard record(message, for: contact.id) else { throw PlatformError.Unavailable }
      clearTyping(from: contact.id, in: .direct(contact.id))
      announceIncoming(
        .direct(contact.id),
        title: contact.requestState == .incoming ? "Message Request" : contact.displayName,
        body: contact.requestState == .incoming
          ? "New message request"
          : message.attachments.previewLine(text: message.text))
    }
  }

  private func recordDirectSystemEvent(
    applicationID: String,
    text: String,
    kind: ChatSystemEvent,
    relayURLs: [String],
    from contact: Contact
  ) throws {
    let id = directHistoryID(applicationID: applicationID, senderIdentity: contact.id)
    guard !conversationStore.contains(messageID: id, for: contact.id) else { return }
    var message = ChatMessage(mine: false, text: text, system: true)
    message.id = id
    message.event = kind
    message.relayRecommendationURLs = relayURLs
    guard record(message, for: contact.id) else { throw PlatformError.Unavailable }
  }

  private func enqueueDirectAcknowledgement(messageID: String, to contact: Contact) throws {
    guard !isIdentityMoveFrozen, let coreClient else { throw PlatformError.Unavailable }
    let id = UUID()
    _ = try coreClient.execute(
      PigeonCoreCommand(
        id: "send-direct-ack:\(id.uuidString.lowercased())",
        body: .sendDirectApplication(
          PigeonSendDirectApplication(
            recipientMemberID: contact.id,
            application: PigeonDirectApplication(
              id: id.uuidString,
              body: .acknowledgement(messageID: messageID)),
            localOnly: usesBluetooth(contact) || relay == nil))))
    let snapshot = try coreClient.stateSnapshot()
    applyCoreSnapshot(snapshot)
    fanOutPairwiseMesh(snapshot: snapshot)
    reconfigurePairwiseRelay(snapshot: snapshot)
  }

  func directHistoryID(applicationID: String, senderIdentity: Data) -> UUID {
    if let id = UUID(uuidString: applicationID) { return id }
    var transcript = Data("pigeon.direct-history-id.v1\0".utf8)
    transcript.append(senderIdentity)
    transcript.append(Data(applicationID.utf8))
    var bytes = Array(SHA256.hash(data: transcript).prefix(16))
    bytes[6] = (bytes[6] & 0x0F) | 0x50
    bytes[8] = (bytes[8] & 0x3F) | 0x80
    return UUID(
      uuid: (
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
      ))
  }
}
