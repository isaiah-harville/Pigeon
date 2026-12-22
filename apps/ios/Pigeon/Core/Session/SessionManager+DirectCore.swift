import Foundation
import PigeonClientSDK
import PigeonFFI

extension SessionManager {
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
          replySnippet: message.replySnippet, linkPreview: message.linkPreview?.forCore,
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

  /// Nil when the sender is not a contact and has not sent a message, which is
  /// what makes someone a request.
  private func contactForDirectCoreEvent(
    _ event: PigeonDirectApplicationReceivedEvent
  ) -> Contact? {
    if let contact = contacts.first(where: { $0.id == event.senderMemberID }) { return contact }
    guard case .message = event.application.body,
      let card = try? ContactCard(bytes: event.senderContactCard),
      card.memberID == event.senderMemberID
    else { return nil }
    return addIncomingRequest(
      card, rootIdentity: event.senderIdentity.isEmpty ? nil : event.senderIdentity)
  }

  /// Returns whether the sender expects an acknowledgement.
  private func applyDirectCoreApplication(
    _ application: PigeonDirectApplication, from contact: Contact
  ) throws -> Bool {
    if case .contactCardUpdate(let card, let issuedAt) = application.body {
      return try absorbContactCardUpdate(card, issuedAt: issuedAt, from: contact)
    }
    if let event = DirectChatEvent(application) { try record(event, from: contact) }
    switch application.body {
    case .message, .reaction, .ephemeralState, .transportState, .screenshotNotice,
      .contactAcceptance, .relayRecommendation:
      return true
    case .acknowledgement, .contactCardUpdate, .edit, .deletion, .readReceipt, .typing:
      return false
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
            senderContactCard: senderContactCard))))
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
              body: .acknowledgement(messageID: messageID))))))
    let snapshot = try coreClient.stateSnapshot()
    applyCoreSnapshot(snapshot)
    reconfigurePairwiseRelay(snapshot: snapshot)
  }
}
