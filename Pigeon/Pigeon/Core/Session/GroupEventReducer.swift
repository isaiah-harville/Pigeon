import Foundation
import PigeonFFI

/// What a reduction needs beyond the event: who this device is, its clock for
/// the edit and delete windows, and whether the chat shows read receipts.
struct GroupReductionContext {
  let localIdentity: Data
  let now: Date
  let showsReadReceipts: Bool
}

extension PigeonCoreEvent {
  /// Nil for an event of a 1:1 chat.
  var groupID: Data? {
    switch body {
    case .groupCreated(let value): value.groupID
    case .groupMessageReceived(let value): value.groupID
    case .groupReactionReceived(let value): value.groupID
    case .groupPolicyChanged(let value): value.groupID
    case .groupDeliveryChanged(let value): value.groupID
    case .groupSecurityWarning(let value): value.groupID
    case .groupInviteeNotAdded(let value): value.groupID
    case .groupMessageEdited(let value): value.groupID
    case .groupMessageDeleted(let value): value.groupID
    case .groupMessagesRead(let value): value.groupID
    case .groupTypingChanged(let value): value.groupID
    case .directApplicationReceived: nil
    }
  }
}

/// Other members choose what is in an event, so no reduction can fail: one
/// that does not fit this history is consumed with no effect. A failure here
/// would keep the event pending and stop every later command.
enum GroupEventReducer {
  static func reduce(
    _ event: PigeonCoreEvent,
    into conversation: inout GroupConversation,
    context: GroupReductionContext
  ) {
    guard event.groupID == conversation.id, !conversation.hasProcessed(event.id) else { return }
    let localIdentity = context.localIdentity
    switch event.body {
    case .groupCreated(let value):
      reduceCreated(value, eventID: event.id, into: &conversation, localIdentity: localIdentity)
    case .groupMessageReceived(let value):
      reduceMessage(value, into: &conversation, localIdentity: localIdentity)
    case .groupMessageEdited, .groupMessageDeleted, .groupMessagesRead:
      reduceChange(event.body, into: &conversation, context: context)
    case .groupTypingChanged, .directApplicationReceived:
      return
    case .groupReactionReceived(let value):
      reduceReaction(value, into: &conversation)
    case .groupPolicyChanged(let value):
      reducePolicy(value, eventID: event.id, into: &conversation, localIdentity: localIdentity)
    case .groupDeliveryChanged(let value):
      reduceDelivery(value, into: &conversation)
    case .groupSecurityWarning(let value):
      reduceWarning(value, eventID: event.id, into: &conversation)
    case .groupInviteeNotAdded(let value):
      conversation.messages.append(
        GroupChatEntry(
          id: event.id, senderIdentity: nil, mine: false,
          content: .status(.inviteeNotAdded(subject: value.inviteeIdentity, reason: value.reason)),
          epoch: value.epoch))
    }
    conversation.markProcessed(event.id)
  }

  private static func reduceReaction(
    _ event: PigeonGroupReactionReceivedEvent,
    into conversation: inout GroupConversation
  ) {
    guard isCanonicalMessageID(event.targetMessageID),
      let index = conversation.messages.firstIndex(where: { $0.id == event.targetMessageID }),
      conversation.messages[index].content != .deletedForEveryone
    else { return }
    conversation.messages[index].reactions[event.senderIdentity] =
      event.reaction.isEmpty ? nil : event.reaction
  }

  private static func reduceDelivery(
    _ event: PigeonGroupDeliveryChangedEvent,
    into conversation: inout GroupConversation
  ) {
    guard isCanonicalMessageID(event.messageID), let state = delivery(from: event.state),
      let index = conversation.messages.firstIndex(where: { $0.id == event.messageID })
    else { return }
    conversation.messages[index].delivery = GroupDeliverySummary(
      state: state,
      deliveredCount: event.deliveredCount,
      intendedCount: event.intendedCount)
  }

  private static func reduceCreated(
    _ event: PigeonGroupCreatedEvent,
    eventID: String,
    into conversation: inout GroupConversation,
    localIdentity: Data
  ) {
    conversation.messages.append(
      GroupChatEntry(
        id: eventID,
        senderIdentity: event.ownerIdentity,
        mine: event.ownerIdentity == localIdentity,
        content: .status(.created(owner: event.ownerIdentity)),
        epoch: event.epoch))
  }

  private static func reduceMessage(
    _ event: PigeonGroupMessageReceivedEvent,
    into conversation: inout GroupConversation,
    localIdentity: Data
  ) {
    guard isCanonicalMessageID(event.messageID) else { return }
    if !conversation.messages.contains(where: { $0.id == event.messageID }) {
      // swiftlint:disable:next optional_data_string_conversion
      let text = String(decoding: event.body, as: UTF8.self)
      var entry = GroupChatEntry(
        id: event.messageID,
        senderIdentity: event.senderIdentity,
        mine: event.senderIdentity == localIdentity,
        content: .message(text, replyToMessageID: event.replyToMessageID),
        epoch: event.epoch)
      entry.linkPreview = event.linkPreview?.cleanedForDisplay
      entry.attachments = event.attachments.map(MessageAttachment.init(received:))
      conversation.messages.append(entry)
    }
  }

  private static func isCanonicalMessageID(_ value: String) -> Bool {
    value.utf8.count == 32
      && value.utf8.allSatisfy { byte in
        (UInt8(ascii: "0")...UInt8(ascii: "9")).contains(byte)
          || (UInt8(ascii: "a")...UInt8(ascii: "f")).contains(byte)
      }
  }

  private static func reducePolicy(
    _ event: PigeonGroupPolicyChangedEvent,
    eventID: String,
    into conversation: inout GroupConversation,
    localIdentity: Data
  ) {
    guard let status = status(from: event) else { return }
    conversation.messages.append(
      GroupChatEntry(
        id: eventID,
        senderIdentity: event.actorIdentity,
        mine: event.actorIdentity == localIdentity,
        content: .status(status),
        epoch: event.epoch))
  }

  private static func reduceWarning(
    _ event: PigeonGroupSecurityWarningEvent,
    eventID: String,
    into conversation: inout GroupConversation
  ) {
    conversation.messages.append(
      GroupChatEntry(
        id: eventID,
        senderIdentity: nil,
        mine: false,
        content: .securityWarning(code: event.code, evidenceID: event.evidenceID),
        epoch: event.epoch))
  }

  private static func status(
    from event: PigeonGroupPolicyChangedEvent
  ) -> GroupStatusEvent? {
    switch event.kind {
    case .memberAdded:
      return .memberAdded(actor: event.actorIdentity, subject: event.subjectIdentity)
    case .memberRemoved:
      return .memberRemoved(actor: event.actorIdentity, subject: event.subjectIdentity)
    case .memberLeft:
      return .memberLeft(actor: event.actorIdentity, subject: event.subjectIdentity)
    case .adminPromoted:
      return .adminPromoted(actor: event.actorIdentity, subject: event.subjectIdentity)
    case .adminDemoted:
      return .adminDemoted(actor: event.actorIdentity, subject: event.subjectIdentity)
    case .nameChanged:
      return .nameChanged(actor: event.actorIdentity, name: event.name)
    case .meshChanged:
      return .meshChanged(actor: event.actorIdentity, enabled: event.meshEnabled)
    case .relayChanged:
      return .relayChanged(actor: event.actorIdentity, relayURL: event.relayURL)
    case .dissolved:
      return .dissolved(actor: event.actorIdentity)
    case .unspecified, .unknown:
      return nil
    }
  }

  private static func delivery(
    from state: PigeonGroupDeliveryState
  ) -> GroupDeliveryStatus? {
    switch state {
    case .sending: return .sending
    case .sent: return .sent
    case .deliveredTo: return .deliveredTo
    case .delivered: return .delivered
    case .failed: return .failed
    case .expired: return .expired
    case .unspecified, .unknown:
      return nil
    }
  }
}
