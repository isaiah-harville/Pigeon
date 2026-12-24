import Foundation

@testable import Pigeon
@testable import PigeonFFI

/// Chats as versions up to 2.6 saved them, with everything they could hold.
struct RandomChats {
  private struct Generator: RandomNumberGenerator {
    var state: UInt64
    mutating func next() -> UInt64 {
      state &+= 0x9E37_79B9_7F4A_7C15
      var value = state
      value = (value ^ (value >> 30)) &* 0xBF58_476D_1CE4_E5B9
      value = (value ^ (value >> 27)) &* 0x94D0_49BB_1331_11EB
      return value ^ (value >> 31)
    }
  }

  private let state: ReleasedState
  private var random: Generator
  let strayChats: Set<String> = [Data(repeating: 9, count: 32).base64EncodedString()]

  init(state: ReleasedState, seed: UInt64) {
    self.state = state
    random = Generator(state: seed)
  }

  mutating func fill(_ saved: inout PersistedState) {
    for contact in [state.bob, state.carol] {
      saved.conversations[contact.base64EncodedString()] = messages(200)
    }
    for chat in strayChats { saved.conversations[chat] = messages(3) }
    for group in [state.birds, state.owls] {
      var conversation = GroupConversation(id: group)
      conversation.messages = entries(200, in: group)
      conversation.rememberFormerRelay("wss://former.example/ws")
      saved.groupConversations[group.base64EncodedString()] = PersistedGroup(conversation)
    }
    saved.conversationSettings?.entries[ConversationID.direct(state.bob).storageKey] =
      ConversationSettings()
  }

  private mutating func chance(_ percent: Int) -> Bool {
    Int.random(in: 0..<100, using: &random) < percent
  }

  private mutating func bytes(_ count: Int) -> Data {
    Data((0..<count).map { _ in UInt8.random(in: 0...255, using: &random) })
  }

  /// Mostly in order. Some repeat, some run backwards, some are finer than a
  /// millisecond.
  private mutating func date(after last: Date) -> Date {
    switch Int.random(in: 0..<10, using: &random) {
    case 0: last
    case 1: last.addingTimeInterval(-Double.random(in: 0...90, using: &random))
    case 2...5: last.addingTimeInterval(Double(Int.random(in: 1...90_000, using: &random)))
    default: last.addingTimeInterval(Double.random(in: 0...3_600, using: &random))
    }
  }

  private mutating func text() -> String {
    ["", "ok", "two\nlines", "https://example.com/page", "\u{202E}turned", "👩‍👩‍👧 and é"]
      .randomElement(using: &random)! + " \(Int.random(in: 0...9_999, using: &random))"
  }

  private mutating func edits(before date: Date) -> MessageEditHistory? {
    guard chance(15) else { return nil }
    var history = MessageEditHistory(editedAt: date)
    for _ in 0..<Int.random(in: 1...4, using: &random) {
      history.record(previous: text(), editedAt: date.addingTimeInterval(30.123_456))
    }
    return history
  }

  private mutating func preview() -> MessageLinkPreview? {
    guard chance(15) else { return nil }
    return MessageLinkPreview(
      url: "https://example.com/page", title: "A page", siteName: "Example",
      description: chance(50) ? "About\nit" : "", imageAttachmentIndex: chance(30) ? 0 : nil)
  }

  private mutating func attachments() -> [MessageAttachment] {
    guard chance(20) else { return [] }
    return (0..<Int.random(in: 1...3, using: &random)).map { _ in attachment() }
  }

  private mutating func attachment() -> MessageAttachment {
    let isLocal = chance(20)
    var pointer = Pigeon_Wire_V1_AttachmentPointer()
    pointer.relayURL = "wss://files.example/ws"
    pointer.chunkLocators = [bytes(32)]
    pointer.key = bytes(32)
    pointer.size = 1_234
    pointer.mediaType = "image/jpeg"
    pointer.width = 640
    pointer.height = 480
    pointer.thumbnail = bytes(40)
    if chance(30) { pointer.fileName = "photo.jpg" }
    let encoded = PigeonAttachmentPointer(proto: pointer).encoded
    let states: [MessageAttachment.State] =
      isLocal ? [.uploadFailed] : [.remote, .stored, .fetchFailed, .saveFailed, .missing]
    let state = states.randomElement(using: &random)!
    let id =
      isLocal || (state == .stored && chance(50))
      ? MessageAttachment.localID() : MessageAttachment.id(ofPointer: encoded)
    return MessageAttachment(
      id: id, mediaType: "image/jpeg", fileName: pointer.fileName.isEmpty ? nil : "photo.jpg",
      size: 1_234, width: 640, height: 480, durationMilliseconds: 0,
      thumbnail: pointer.thumbnail, pointer: isLocal ? nil : encoded, state: state)
  }

  private mutating func messages(_ count: Int) -> [ChatMessage] {
    var last = Date(timeIntervalSinceNow: -10_000_000)
    return (0..<count).map { _ in
      last = date(after: last)
      return message(at: last)
    }
  }

  private mutating func message(at date: Date) -> ChatMessage {
    let mine = chance(50)
    let deliveries: [DeliveryStatus] = [.sending, .sent, .delivered, .failed, .expired]
    var message = ChatMessage(
      mine: mine, text: text(), delivery: mine ? deliveries.randomElement(using: &random) : nil,
      system: false)
    message.date = date
    if !mine, chance(50) { message.sentAt = date.addingTimeInterval(-3.5) }
    if mine, chance(10) { message.resentAt = date.addingTimeInterval(9.75) }
    if mine, chance(30) { message.readAt = date.addingTimeInterval(60.000_4) }
    if chance(30) {
      message.transport = [.bluetooth, .localWiFi, .relay(host: "relay.example")]
        .randomElement(using: &random)
    }
    switch Int.random(in: 0..<20, using: &random) {
    case 0: return notice(.screenshot, from: message)
    case 1: return notice(.contactAccepted, from: message)
    case 2: return notice(.relayRecommendation, from: message)
    case 3: return notice(nil, from: message)
    case 4:
      message.text = ""
      message.deletedForEveryone = true
      return message
    default: break
    }
    if chance(20) { message.personalReaction = "👍" }
    if chance(20) { message.otherReactions = ["🎉"] }
    if chance(20) { message.replySnippet = "what you said" }
    message.linkPreview = preview()
    message.edits = edits(before: date)
    message.attachments = attachments()
    return message
  }

  private func notice(_ event: ChatSystemEvent?, from message: ChatMessage) -> ChatMessage {
    var notice = message
    notice.system = true
    notice.event = event
    notice.text = "A line about \(event?.rawValue ?? "nothing")"
    if event == .relayRecommendation {
      notice.relayRecommendationURLs = ["wss://shared.example/ws"]
    }
    return notice
  }

  private mutating func entries(_ count: Int, in group: Data) -> [GroupChatEntry] {
    var last = Date(timeIntervalSinceNow: -9_000_000)
    return (0..<count).map { _ in
      last = date(after: last)
      var entry = entry()
      entry.date = last
      return entry
    }
  }

  private mutating func entry() -> GroupChatEntry {
    let members = [state.myID, state.bob, state.carol]
    let sender = members.randomElement(using: &random)!
    let mine = sender == state.myID
    func make(_ id: String, _ content: GroupChatContent, sender: Data? = nil) -> GroupChatEntry {
      GroupChatEntry(
        id: id, sender: sender, mine: sender == state.myID, content: content)
    }
    switch Int.random(in: 0..<20, using: &random) {
    case 0:
      return make("status-\(bytes(8).hexEncoded)", .status(.nameChanged(actor: sender, name: "B")))
    case 1:
      return make(
        "warning-\(bytes(8).hexEncoded)", .securityWarning(code: 3, evidenceID: bytes(32)))
    case 2: return make(bytes(16).hexEncoded, .deleted, sender: sender)
    case 3: return make(bytes(16).hexEncoded, .deletedForEveryone, sender: sender)
    case 4:
      var failed = make(
        SessionManager.localGroupEntryPrefix + UUID().uuidString.lowercased(),
        .message(text(), replyToMessageID: nil), sender: state.myID)
      failed.delivery = GroupDeliverySummary(state: .failed, deliveredCount: 0, intendedCount: 2)
      return failed
    default: break
    }
    var entry = make(
      bytes(16).hexEncoded,
      .message(text(), replyToMessageID: chance(20) ? bytes(16).hexEncoded : nil), sender: sender)
    if mine {
      entry.delivery = GroupDeliverySummary(
        state: .deliveredTo, deliveredCount: 1, intendedCount: 2)
      if chance(40) { entry.readers = [state.bob] }
    }
    if chance(30) { entry.reactions = [state.carol: "🎉"] }
    if chance(20) { entry.reactions[state.myID] = "👍" }
    entry.linkPreview = preview()
    entry.edits = edits(before: entry.date)
    entry.attachments = attachments()
    return entry
  }
}
