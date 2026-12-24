import Foundation

/// What a reduction needs beyond the event: who this device is, its clock for
/// the edit and delete windows, and whether the chat shows read receipts.
struct GroupReductionContext {
  let localMember: Data
  /// The user's other devices.
  var otherDevices: Set<Data> = []
  let now: Date
  let showsReadReceipts: Bool

  func isMine(_ member: Data?) -> Bool {
    member.map { $0 == localMember || otherDevices.contains($0) } ?? false
  }
}

/// Other members choose what is in an event, so no reduction can fail: one
/// that does not fit this history is consumed with no effect. A failure here
/// would keep the event pending and stop every later command.
enum GroupEventReducer {
  static func reduce(
    _ event: GroupChatEvent, id: String,
    into conversation: inout GroupConversation,
    context: GroupReductionContext
  ) {
    switch event {
    case .typing:
      return
    case .created(let owner):
      append(.created(owner: owner), id: id, to: &conversation, context: context)
    case .changed(let status):
      append(status, id: id, to: &conversation, context: context)
    case .message(let message):
      reduceMessage(message, into: &conversation, context: context)
    case .delivery(let messageID, let summary):
      reduceDelivery(summary, of: messageID, into: &conversation)
    case .reaction(let messageID, let emoji, let member):
      reduceReaction(emoji, to: messageID, by: member, into: &conversation)
    case .edited(let messageID, let text, let member):
      conversation.applyEdit(to: messageID, text: text, by: member, at: context.now)
    case .deleted(let messageID, let member):
      conversation.applyDeletionForEveryone(of: messageID, by: member, at: context.now)
    case .read(let messageIDs, let member):
      if context.showsReadReceipts { conversation.recordRead(messageIDs, by: member) }
    case .securityWarning(let code, let evidenceID):
      append(
        GroupChatEntry(
          id: id, sender: nil, mine: false,
          content: .securityWarning(code: code, evidenceID: evidenceID)), to: &conversation)
    }
  }

  /// An event that comes again after a crash adds nothing.
  private static func append(_ entry: GroupChatEntry, to conversation: inout GroupConversation) {
    guard !conversation.messages.contains(where: { $0.id == entry.id }) else { return }
    conversation.messages.append(entry)
  }

  private static func append(
    _ status: GroupStatusEvent, id: String, to conversation: inout GroupConversation,
    context: GroupReductionContext
  ) {
    append(
      GroupChatEntry(
        id: id, sender: status.actor, mine: context.isMine(status.actor),
        content: .status(status)), to: &conversation)
  }

  private static func reduceMessage(
    _ message: IncomingGroupMessage, into conversation: inout GroupConversation,
    context: GroupReductionContext
  ) {
    guard isCanonicalMessageID(message.id) else { return }
    var entry = GroupChatEntry(
      id: message.id, sender: message.sender, mine: context.isMine(message.sender),
      content: .message(message.text, replyToMessageID: message.replyToMessageID))
    entry.linkPreview = message.linkPreview?.cleanedForDisplay
    entry.attachments = message.attachments
    append(entry, to: &conversation)
  }

  private static func reduceDelivery(
    _ summary: GroupDeliverySummary, of messageID: String,
    into conversation: inout GroupConversation
  ) {
    guard isCanonicalMessageID(messageID),
      let index = conversation.messages.firstIndex(where: { $0.id == messageID })
    else { return }
    conversation.messages[index].delivery = summary
  }

  private static func reduceReaction(
    _ emoji: String?, to messageID: String, by member: Data,
    into conversation: inout GroupConversation
  ) {
    guard isCanonicalMessageID(messageID),
      let index = conversation.messages.firstIndex(where: { $0.id == messageID }),
      conversation.messages[index].content != .deletedForEveryone
    else { return }
    conversation.messages[index].reactions[member] = emoji
  }

  nonisolated static func isCanonicalMessageID(_ value: String) -> Bool {
    value.utf8.count == 32
      && value.utf8.allSatisfy { byte in
        (UInt8(ascii: "0")...UInt8(ascii: "9")).contains(byte)
          || (UInt8(ascii: "a")...UInt8(ascii: "f")).contains(byte)
      }
  }
}
