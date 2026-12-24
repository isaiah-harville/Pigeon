import Foundation

nonisolated enum DeliveryStatus: String, Codable {
  case sending
  case sent
  case delivered
  case failed
  case expired

  func timedOut(age: TimeInterval, window: TimeInterval) -> Bool {
    self == .sending && age >= window
  }

  func expired(age: TimeInterval, retention: TimeInterval) -> Bool {
    switch self {
    case .delivered, .expired: return false
    case .sending, .sent, .failed: return age >= retention
    }
  }

  var needsAttention: Bool { self == .failed || self == .expired }
}

nonisolated enum ChatSystemEvent: String, Codable {
  case screenshot
  case contactAccepted = "contact_accepted"
  case relayRecommendation = "relay_recommendation"
  /// A contact added or removed a device, or one of them missed messages.
  case devices
}

nonisolated struct ChatMessage: Identifiable, Equatable, Codable, Sendable {
  var id = UUID()
  let mine: Bool
  var text: String
  var date = Date()
  var sentAt: Date?
  /// When the user last pressed Resend.
  var resentAt: Date?
  var delivery: DeliveryStatus?
  var system: Bool = false
  /// Authenticated cooperative event reported by the peer's client. This is not
  /// platform attestation: a modified client can suppress or forge the report.
  var event: ChatSystemEvent?
  /// Up to 2.6 the store kept this notice of an ephemeral chat until it arrived.
  private(set) var transientOutbox = false
  var transport: TransportChannel?
  var personalReaction: String?
  var otherReactions: [String] = []
  var replySnippet: String?
  var relayRecommendationURLs: [String] = []
  var linkPreview: MessageLinkPreview?
  var edits: MessageEditHistory?
  var deletedForEveryone = false
  /// When the other side last reported it displayed this message.
  var readAt: Date?
  var attachments: [MessageAttachment] = []
  /// The message in history that this row shows. It is not part of the row's
  /// own encoding.
  var kept: KeptRow?

  var lastSentAt: Date { resentAt ?? date }

  var pending: Bool {
    guard let delivery else { return false }
    return delivery != .delivered && delivery != .expired
  }

  init(mine: Bool, text: String) {
    self.init(mine: mine, text: text, delivery: nil, system: false)
  }

  init(mine: Bool, text: String, pending: Bool) {
    self.init(mine: mine, text: text, delivery: pending ? .sending : nil, system: false)
  }

  init(mine: Bool, text: String, system: Bool) {
    self.init(mine: mine, text: text, delivery: nil, system: system)
  }

  init(mine: Bool, text: String, delivery: DeliveryStatus?, system: Bool) {
    self.mine = mine
    self.text = text
    self.delivery = delivery
    self.system = system
  }

  private enum CodingKeys: String, CodingKey {
    case id, mine, text, date, sentAt, delivery, pending, system, transport
    case personalReaction, otherReactions, replySnippet, event, transientOutbox
    case relayRecommendationURLs, linkPreview, edits, deletedForEveryone, readAt
    case attachments, resentAt
  }

  init(from decoder: Decoder) throws {
    let container = try decoder.container(keyedBy: CodingKeys.self)
    id = (try? container.decode(UUID.self, forKey: .id)) ?? UUID()
    mine = try container.decode(Bool.self, forKey: .mine)
    text = try container.decode(String.self, forKey: .text)
    date = (try? container.decode(Date.self, forKey: .date)) ?? Date()
    sentAt = try? container.decode(Date.self, forKey: .sentAt)
    delivery = Self.decodeDelivery(from: container, mine: mine)
    system = (try? container.decode(Bool.self, forKey: .system)) ?? false
    event = try? container.decode(ChatSystemEvent.self, forKey: .event)
    transientOutbox = (try? container.decode(Bool.self, forKey: .transientOutbox)) ?? false
    transport = try? container.decode(TransportChannel.self, forKey: .transport)
    personalReaction = try? container.decode(String.self, forKey: .personalReaction)
    otherReactions = (try? container.decode([String].self, forKey: .otherReactions)) ?? []
    replySnippet = try? container.decode(String.self, forKey: .replySnippet)
    relayRecommendationURLs =
      (try? container.decode([String].self, forKey: .relayRecommendationURLs)) ?? []
    linkPreview = try? container.decode(MessageLinkPreview.self, forKey: .linkPreview)
    edits = try? container.decode(MessageEditHistory.self, forKey: .edits)
    deletedForEveryone = (try? container.decode(Bool.self, forKey: .deletedForEveryone)) ?? false
    readAt = try? container.decode(Date.self, forKey: .readAt)
    resentAt = try? container.decode(Date.self, forKey: .resentAt)
    attachments =
      try container.decodeIfPresent([MessageAttachment].self, forKey: .attachments) ?? []
  }

  func encode(to encoder: Encoder) throws {
    var container = encoder.container(keyedBy: CodingKeys.self)
    try container.encode(id, forKey: .id)
    try container.encode(mine, forKey: .mine)
    try container.encode(text, forKey: .text)
    try container.encode(date, forKey: .date)
    try container.encodeIfPresent(sentAt, forKey: .sentAt)
    try container.encodeIfPresent(delivery, forKey: .delivery)
    try container.encode(system, forKey: .system)
    try container.encodeIfPresent(event, forKey: .event)
    if transientOutbox { try container.encode(true, forKey: .transientOutbox) }
    try container.encodeIfPresent(transport, forKey: .transport)
    try container.encodeIfPresent(personalReaction, forKey: .personalReaction)
    try container.encode(otherReactions, forKey: .otherReactions)
    try container.encodeIfPresent(replySnippet, forKey: .replySnippet)
    if !relayRecommendationURLs.isEmpty {
      try container.encode(relayRecommendationURLs, forKey: .relayRecommendationURLs)
    }
    try container.encodeIfPresent(linkPreview, forKey: .linkPreview)
    try container.encodeIfPresent(edits, forKey: .edits)
    if deletedForEveryone { try container.encode(true, forKey: .deletedForEveryone) }
    try container.encodeIfPresent(readAt, forKey: .readAt)
    try container.encodeIfPresent(resentAt, forKey: .resentAt)
    if !attachments.isEmpty {
      try container.encode(attachments, forKey: .attachments)
    }
  }

  private static func decodeDelivery(
    from container: KeyedDecodingContainer<CodingKeys>, mine: Bool
  ) -> DeliveryStatus? {
    if let status = try? container.decode(DeliveryStatus.self, forKey: .delivery) {
      return status
    }
    guard mine, let legacyPending = try? container.decode(Bool.self, forKey: .pending) else {
      return nil
    }
    return legacyPending ? .sent : .delivered
  }
}
