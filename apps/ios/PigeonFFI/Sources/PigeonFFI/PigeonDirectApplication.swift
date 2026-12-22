import Foundation

public struct PigeonSendDirectApplication: Equatable, Sendable {
  public let recipientMemberID: Data
  public let application: PigeonDirectApplication
  /// This client's own version 4 card, on the first message of a message
  /// request only.
  public let senderContactCard: Data

  public init(
    recipientMemberID: Data, application: PigeonDirectApplication,
    senderContactCard: Data = Data()
  ) {
    self.recipientMemberID = recipientMemberID
    self.application = application
    self.senderContactCard = senderContactCard
  }
}

public struct PigeonDirectApplication: Equatable, Sendable {
  public enum Body: Equatable, Sendable {
    case message(PigeonDirectMessage)
    case acknowledgement(messageID: String)
    case reaction(messageID: String, emoji: String?)
    case ephemeralState(enabled: Bool)
    case transportState(PigeonDirectTransportMode)
    case screenshotNotice
    case contactAcceptance
    case relayRecommendation(urls: [String])
    /// The sender's current version 4 card, sent when its relays change.
    /// The core checks that the card names the sender.
    case contactCardUpdate(card: Data, issuedAtMilliseconds: UInt64)
    /// The full new text of a message this device sent. Empty only when the
    /// original has an attachment.
    case edit(messageID: String, text: String)
    case deletion(messageID: String)
    /// The messages from the recipient this device displayed, 1 to 128 ids.
    case readReceipt(messageIDs: [String])
    /// Sent live only: never stored by a relay.
    case typing(isTyping: Bool)
  }

  public let id: String
  public let body: Body

  public init(id: String, body: Body) {
    self.id = id
    self.body = body
  }
}

public struct PigeonDirectMessage: Equatable, Sendable {
  public let text: String
  public let replySnippet: String?
  public let senderTimestampMilliseconds: Int64
  public let linkPreview: PigeonLinkPreview?
  public let attachments: [PigeonAttachmentPointer]

  public init(
    text: String, senderTimestampMilliseconds: Int64,
    replySnippet: String? = nil, linkPreview: PigeonLinkPreview? = nil,
    attachments: [PigeonAttachmentPointer] = []
  ) {
    self.text = text
    self.replySnippet = replySnippet
    self.senderTimestampMilliseconds = senderTimestampMilliseconds
    self.linkPreview = linkPreview
    self.attachments = attachments
  }
}

/// Which links a chat uses. Pigeon delivers only over relays and sends `relay`
/// to contacts whose app may still have the chat set to `local`.
public enum PigeonDirectTransportMode: Equatable, Sendable {
  case relay
  case local
  case unknown(Int)
}

public struct PigeonDirectApplicationReceivedEvent: Equatable, Sendable {
  /// The sender's ML-DSA-65 root key.
  public let senderIdentity: Data
  public let senderMemberID: Data
  public let application: PigeonDirectApplication
  /// The sender's card, on the first message of a message request only. The
  /// core has checked its member id against the authenticated sender.
  public let senderContactCard: Data

  public init(
    senderIdentity: Data, senderMemberID: Data, application: PigeonDirectApplication,
    senderContactCard: Data = Data()
  ) {
    self.senderIdentity = senderIdentity
    self.senderMemberID = senderMemberID
    self.application = application
    self.senderContactCard = senderContactCard
  }
}
