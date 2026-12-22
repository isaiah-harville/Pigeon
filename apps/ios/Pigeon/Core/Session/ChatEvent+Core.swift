import Foundation
import PigeonFFI

extension SessionManager.GroupHistoryEvent {
  /// Nil for a 1:1 event, and for anything a newer app sends that this one
  /// cannot name.
  init?(_ event: PigeonCoreEvent) {
    guard let (groupID, body) = Self.read(event.body) else { return nil }
    self.init(id: event.id, groupID: groupID, event: body)
  }

  private static func read(_ body: PigeonCoreEvent.Body) -> (Data, GroupChatEvent)? {
    switch body {
    case .groupMessageReceived(let value):
      return (value.groupID, .message(IncomingGroupMessage(value)))
    case .groupReactionReceived(let value):
      return (
        value.groupID,
        .reaction(
          messageID: value.targetMessageID, emoji: value.reaction.isEmpty ? nil : value.reaction,
          by: member(value.senderIdentity))
      )
    case .groupMessageEdited(let value):
      guard let text = String(data: value.body, encoding: .utf8) else { return nil }
      return (
        value.groupID,
        .edited(messageID: value.targetMessageID, text: text, by: member(value.senderIdentity))
      )
    case .groupMessageDeleted(let value):
      return (
        value.groupID,
        .deleted(messageID: value.targetMessageID, by: member(value.senderIdentity))
      )
    case .groupMessagesRead(let value):
      return (value.groupID, .read(messageIDs: value.messageIDs, by: member(value.readerIdentity)))
    case .groupTypingChanged(let value):
      return (value.groupID, .typing(value.typing, by: member(value.senderIdentity)))
    default:
      return readChange(of: body)
    }
  }

  /// Everything that is not a member's message or an answer to one.
  private static func readChange(of body: PigeonCoreEvent.Body) -> (Data, GroupChatEvent)? {
    switch body {
    case .groupCreated(let value):
      return (value.groupID, .created(owner: member(value.ownerIdentity)))
    case .groupPolicyChanged(let value):
      return GroupStatusEvent(value).map { (value.groupID, .changed($0)) }
    case .groupDeliveryChanged(let value):
      return GroupDeliverySummary(value).map { summary in
        (value.groupID, .delivery(messageID: value.messageID, summary))
      }
    case .groupSecurityWarning(let value):
      return (value.groupID, .securityWarning(code: value.code, evidenceID: value.evidenceID))
    case .groupInviteeNotAdded(let value):
      return (
        value.groupID,
        .changed(.inviteeNotAdded(subject: member(value.inviteeIdentity), reason: value.reason))
      )
    default:
      return nil
    }
  }
}

/// The core names people by root key.
private func member(_ rootKey: Data) -> Data { MemberID.of(rootKey: rootKey) ?? rootKey }

extension IncomingGroupMessage {
  init(_ event: PigeonGroupMessageReceivedEvent) {
    self.init(
      id: event.messageID, sender: member(event.senderIdentity),
      // A member can send any bytes, so text that is not UTF-8 is shown with
      // replacement characters rather than refused.
      // swiftlint:disable:next optional_data_string_conversion
      text: String(decoding: event.body, as: UTF8.self),
      replyToMessageID: event.replyToMessageID,
      linkPreview: event.linkPreview.map(MessageLinkPreview.init),
      attachments: event.attachments.map(MessageAttachment.init(received:)))
  }
}

extension GroupStatusEvent {
  init?(_ event: PigeonGroupPolicyChangedEvent) {
    let actor = member(event.actorIdentity)
    let subject = member(event.subjectIdentity)
    switch event.kind {
    case .memberAdded: self = .memberAdded(actor: actor, subject: subject)
    case .memberRemoved: self = .memberRemoved(actor: actor, subject: subject)
    case .memberLeft: self = .memberLeft(actor: actor, subject: subject)
    case .adminPromoted: self = .adminPromoted(actor: actor, subject: subject)
    case .adminDemoted: self = .adminDemoted(actor: actor, subject: subject)
    case .nameChanged: self = .nameChanged(actor: actor, name: event.name)
    case .relayChanged: self = .relayChanged(actor: actor, relayURL: event.relayURL)
    case .dissolved: self = .dissolved(actor: actor)
    case .unspecified, .unknown: return nil
    }
  }
}

extension GroupDeliverySummary {
  init?(_ event: PigeonGroupDeliveryChangedEvent) {
    let state: GroupDeliveryStatus
    switch event.state {
    case .sending: state = .sending
    case .sent: state = .sent
    case .deliveredTo: state = .deliveredTo
    case .delivered: state = .delivered
    case .failed: state = .failed
    case .expired: state = .expired
    case .unspecified, .unknown: return nil
    }
    self.init(
      state: state, deliveredCount: event.deliveredCount, intendedCount: event.intendedCount)
  }
}

extension MessageLinkPreview {
  init(_ preview: PigeonLinkPreview) {
    self.init(
      url: preview.url, title: preview.title, siteName: preview.siteName,
      description: preview.description, imageAttachmentIndex: preview.imageAttachmentIndex)
  }
}
