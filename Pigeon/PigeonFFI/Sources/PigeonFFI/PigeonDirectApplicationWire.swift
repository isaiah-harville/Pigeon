import Foundation

extension PigeonSendDirectApplication {
  func proto() throws -> Pigeon_Wire_V1_SendDirectApplication {
    var body = Pigeon_Wire_V1_SendDirectApplication()
    body.recipientMemberID = recipientMemberID
    body.application = try application.proto()
    body.localOnly = localOnly
    body.senderContactCard = senderContactCard
    return body
  }
}

extension PigeonDirectApplication {
  func proto() throws -> Pigeon_Wire_V1_DirectApplication {
    var application = Pigeon_Wire_V1_DirectApplication()
    application.applicationID = id
    switch body {
    case .message(let value):
      application.message = value.proto
    case .acknowledgement(let messageID):
      var acknowledgement = Pigeon_Wire_V1_DirectAcknowledgement()
      acknowledgement.messageID = messageID
      application.acknowledgement = acknowledgement
    case .reaction(let messageID, let emoji):
      var reaction = Pigeon_Wire_V1_DirectReaction()
      reaction.messageID = messageID
      if let emoji { reaction.emoji = emoji }
      application.reaction = reaction
    case .ephemeralState(let enabled):
      var state = Pigeon_Wire_V1_DirectEphemeralState()
      state.enabled = enabled
      application.ephemeralState = state
    case .transportState(let mode):
      var state = Pigeon_Wire_V1_DirectTransportState()
      state.mode = try mode.proto()
      application.transportState = state
    case .screenshotNotice:
      application.screenshotNotice = Pigeon_Wire_V1_DirectScreenshotNotice()
    case .contactAcceptance:
      application.contactAcceptance = Pigeon_Wire_V1_DirectContactAcceptance()
    case .relayRecommendation(let urls):
      var recommendation = Pigeon_Wire_V1_DirectRelayRecommendation()
      recommendation.relayUrls = urls
      application.relayRecommendation = recommendation
    case .contactCardUpdate(let card, let issuedAt):
      application.contactCardUpdate = .init(card: card, issuedAt: issuedAt)
    case .edit, .deletion, .readReceipt, .typing:
      encodeChange(into: &application)
    }
    return application
  }

  private func encodeChange(into application: inout Pigeon_Wire_V1_DirectApplication) {
    switch body {
    case .edit(let messageID, let text):
      var edit = Pigeon_Wire_V1_DirectEdit()
      edit.messageID = messageID
      edit.text = text
      application.edit = edit
    case .deletion(let messageID):
      var deletion = Pigeon_Wire_V1_DirectDeletion()
      deletion.messageID = messageID
      application.deletion = deletion
    case .readReceipt(let messageIDs):
      var receipt = Pigeon_Wire_V1_DirectReadReceipt()
      receipt.messageIds = messageIDs
      application.readReceipt = receipt
    case .typing(let isTyping):
      var typing = Pigeon_Wire_V1_DirectTyping()
      typing.typing = isTyping
      application.typing = typing
    default:
      break
    }
  }

  init(proto: Pigeon_Wire_V1_DirectApplication) throws {
    id = proto.applicationID
    switch proto.body {
    case .message(let value):
      body = .message(
        PigeonDirectMessage(
          text: value.text, senderTimestampMilliseconds: value.senderTimestampMs,
          replySnippet: value.replySnippet.nilIfEmpty,
          linkPreview: value.hasLinkPreview ? PigeonLinkPreview(proto: value.linkPreview) : nil,
          attachments: value.attachments.map(PigeonAttachmentPointer.init(proto:))))
    case .acknowledgement(let value):
      body = .acknowledgement(messageID: value.messageID)
    case .reaction(let value):
      body = .reaction(messageID: value.messageID, emoji: value.hasEmoji ? value.emoji : nil)
    case .ephemeralState(let value):
      body = .ephemeralState(enabled: value.enabled)
    case .transportState(let value):
      body = .transportState(PigeonDirectTransportMode(proto: value.mode))
    case .screenshotNotice:
      body = .screenshotNotice
    case .contactAcceptance:
      body = .contactAcceptance
    case .relayRecommendation(let value):
      body = .relayRecommendation(urls: value.relayUrls)
    case .contactCardUpdate(let value):
      body = .contactCardUpdate(card: value.contactCard, issuedAtMilliseconds: value.issuedAtMs)
    case .edit(let value):
      body = .edit(messageID: value.messageID, text: value.text)
    case .deletion(let value):
      body = .deletion(messageID: value.messageID)
    case .readReceipt(let value):
      body = .readReceipt(messageIDs: value.messageIds)
    case .typing(let value):
      body = .typing(isTyping: value.typing)
    case nil:
      throw PigeonCoreWireError.missingEventBody
    }
  }
}

extension PigeonDirectTransportMode {
  init(proto: Pigeon_Wire_V1_DirectTransportMode) {
    switch proto {
    case .relay: self = .relay
    case .local: self = .local
    case .unspecified: self = .unknown(0)
    case .UNRECOGNIZED(let raw): self = .unknown(raw)
    }
  }

  func proto() throws -> Pigeon_Wire_V1_DirectTransportMode {
    switch self {
    case .relay: return .relay
    case .local: return .local
    case .unknown(let raw): throw PigeonCoreWireError.invalidDirectTransportMode(raw)
    }
  }
}

extension PigeonDirectMessage {
  var proto: Pigeon_Wire_V1_DirectMessage {
    var message = Pigeon_Wire_V1_DirectMessage()
    message.text = text
    message.replySnippet = replySnippet ?? ""
    message.senderTimestampMs = senderTimestampMilliseconds
    if let preview = linkPreview { message.linkPreview = preview.proto }
    message.attachments = attachments.map(\.proto)
    return message
  }
}

extension String {
  var nilIfEmpty: String? { isEmpty ? nil : self }
}

extension Pigeon_Wire_V1_DirectContactCardUpdate {
  init(card: Data, issuedAt: UInt64) {
    self.init()
    contactCard = card
    issuedAtMs = issuedAt
  }
}
