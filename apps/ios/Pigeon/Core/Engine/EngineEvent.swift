import Foundation
import PigeonClientSDK

/// What one of the engine's events means to the app.
nonisolated enum EngineEvent {
  case direct(DirectChatEvent, from: ContactRef)
  case group(SessionManager.GroupHistoryEvent)
  /// A relay stored something this device sent. The id is a message's, or one
  /// no history knows.
  case sent(messageID: String)
  /// A contact receives on other relays now, and the engine already uses them.
  case contactMoved(ContactRef)
  /// Someone linked a second device, and their chat has another name.
  case chatRenamed(from: Data, to: Data)
  /// Someone's devices changed, or one of them missed something.
  case devices(DeviceNotice, chat: Data, eventID: String)
  case ownDevice(OwnDeviceEvent)
  /// Old messages from another of the user's devices are in history.
  case oldMessagesArrived
  /// Nothing the app records. It is acknowledged and forgotten.
  case ignored

  init(_ event: Event) {
    if let direct = Self.direct(event.body) {
      self = direct
    } else if let group = SessionManager.GroupHistoryEvent(event) {
      self = .group(group)
    } else {
      self =
        switch event.body {
        case .sent(let messageID): .sent(messageID: messageID)
        case .contactRelaysChanged(let contact, _): .contactMoved(contact)
        case .person(let person): Self.person(person, id: event.id)
        default: .ignored
        }
    }
  }

  private static func person(_ event: PersonEvent, id: String) -> EngineEvent {
    switch event {
    case .conversationRenamed(let old, let new):
      .chatRenamed(from: member(old), to: member(new))
    case .devicesChanged(_, let chat, let added, let removed, let rejected, let allReplaced, _):
      .devices(
        .changed(DeviceListChange(
          added: added.map(member), removed: removed.map(member), rejected: rejected.map(member),
          allReplaced: allReplaced)),
        chat: member(chat), eventID: id)
    case .deviceMissedMessages(let contact):
      .devices(.deviceMissedMessages, chat: member(contact.conversationId), eventID: id)
    case .messagesMissed(let contact, let count):
      .devices(.messagesMissed(count: count), chat: member(contact.conversationId), eventID: id)
    case .ownDevice(let device, let chat, let action):
      .ownDevice(OwnDeviceEvent(device: member(device), chat: member(chat), action: action))
    case .historyTransferred(let transfer) where transfer.direction == .receiving:
      .oldMessagesArrived
    default: .ignored
    }
  }

  private static func direct(_ body: EventBody) -> EngineEvent? {
    switch body {
    case .message(let from, let id, let text, _, let sentAt, let quote, let preview, let files):
      return .direct(
        .message(IncomingDirectMessage(
          id: id, text: text, sentAt: Date(unixMilliseconds: sentAt), replySnippet: quote,
          linkPreview: preview.map { MessageLinkPreview($0, imageAttachmentIndex: nil) },
          attachments: files.map(MessageAttachment.init(received:)))),
        from: from)
    case .delivered(let contact, let id): return .direct(.delivered(messageID: id), from: contact)
    case .messageEdited(let from, _, let id, let text):
      return .direct(.edited(messageID: id, text: text), from: from)
    case .messageDeleted(let from, _, let id):
      return .direct(.deleted(messageID: id), from: from)
    case .read(let contact, _, let ids): return .direct(.read(messageIDs: ids), from: contact)
    case .typing(let from, let typing): return .direct(.typing(typing), from: from)
    default: return notice(body)
    }
  }

  private static func notice(_ body: EventBody) -> EngineEvent? {
    switch body {
    case .accepted(let contact, let id): .direct(.accepted(id: id), from: contact)
    case .reaction(let from, let id, let emoji):
      .direct(.reaction(messageID: id, emoji: emoji), from: from)
    case .screenshotNotice(let from, let id): .direct(.screenshotNotice(id: id), from: from)
    case .ephemeralChanged(let contact, let enabled):
      .direct(.ephemeralChanged(enabled), from: contact)
    case .relayRecommendation(let from, let id, let urls):
      .direct(.relayRecommendation(id: id, urls: urls), from: from)
    default: nil
    }
  }
}

nonisolated extension SessionManager.GroupHistoryEvent {
  init?(_ event: Event) {
    guard let (group, change) = Self.message(event.body) ?? Self.change(event.body),
      let groupID = Data(hexEncoded: group)
    else { return nil }
    self.init(id: event.id, groupID: groupID, event: change)
  }

  private static func message(_ body: EventBody) -> (String, GroupChatEvent)? {
    switch body {
    case .groupMessage(let group, let from, let id, let text, let reply, let preview, let files):
      return (
        group,
        .message(IncomingGroupMessage(
          id: id, sender: member(from.memberId), text: text, replyToMessageID: reply,
          linkPreview: preview.map { MessageLinkPreview($0, imageAttachmentIndex: nil) },
          attachments: files.map(MessageAttachment.init(received:))))
      )
    case .groupReaction(let group, let from, let id, let emoji):
      return (group, .reaction(messageID: id, emoji: emoji, by: member(from.memberId)))
    case .groupMessageEdited(let group, let from, _, let id, let text):
      return (group, .edited(messageID: id, text: text, by: member(from.memberId)))
    case .groupMessageDeleted(let group, let from, _, let id):
      return (group, .deleted(messageID: id, by: member(from.memberId)))
    case .groupRead(let group, let reader, let ids):
      return (group, .read(messageIDs: ids, by: member(reader.memberId)))
    case .groupTyping(let group, let from, let typing):
      return (group, .typing(typing, by: member(from.memberId)))
    default: return nil
    }
  }

  private static func change(_ body: EventBody) -> (String, GroupChatEvent)? {
    switch body {
    case .groupCreated(let group, _, let owner): return (group, .created(owner: member(owner)))
    case .groupDelivered(let group, let id, let delivered, let intended):
      return (
        group,
        .delivery(
          messageID: id,
          GroupDeliverySummary(
            state: delivered < intended ? .deliveredTo : .delivered, deliveredCount: delivered,
            intendedCount: intended))
      )
    case .groupChanged(let group, let actor, _, let change):
      return (group, .changed(GroupStatusEvent(change, by: member(actor))))
    case .groupInviteeNotAdded(let group, let invitee, let reason):
      return (group, .changed(.inviteeNotAdded(subject: member(invitee), reason: reason)))
    case .person(.groupDeviceChanged(let group, _, let device, let change, _)):
      return (group, .changed(.deviceChanged(device: member(device), joined: change == .joined)))
    case .person(.groupDeviceNotAdded(let group, _, let device)):
      return (group, .changed(.deviceNotAdded(device: member(device))))
    case .groupSecurityWarning(let group, let code, let evidence):
      return (
        group, .securityWarning(code: code, evidenceID: Data(hexEncoded: evidence) ?? Data())
      )
    default: return nil
    }
  }
}

/// The engine names people by the hex of an id.
nonisolated private func member(_ hex: String) -> Data { Data(hexEncoded: hex) ?? Data() }

nonisolated extension GroupStatusEvent {
  init(_ change: GroupChange, by actor: Data) {
    self =
      switch change {
      case .memberAdded(let subject): .memberAdded(actor: actor, subject: member(subject))
      case .memberRemoved(let subject): .memberRemoved(actor: actor, subject: member(subject))
      case .memberLeft(let subject): .memberLeft(actor: actor, subject: member(subject))
      case .adminPromoted(let subject): .adminPromoted(actor: actor, subject: member(subject))
      case .adminDemoted(let subject): .adminDemoted(actor: actor, subject: member(subject))
      case .renamed(let name): .nameChanged(actor: actor, name: name)
      case .relayChanged(let url): .relayChanged(actor: actor, relayURL: url)
      case .dissolved: .dissolved(actor: actor)
      }
  }
}

nonisolated extension MessageLinkPreview {
  init(_ preview: LinkPreview, imageAttachmentIndex: UInt32?) {
    self.init(
      url: preview.url, title: preview.title, siteName: preview.siteName,
      description: preview.description, imageAttachmentIndex: imageAttachmentIndex)
  }
}

nonisolated extension MessageAttachment {
  /// A received attachment, not fetched yet.
  init(received attachment: Attachment) {
    self.init(
      id: Self.id(ofPointer: attachment.pointer), mediaType: attachment.mediaType,
      fileName: attachment.fileName, size: attachment.size, width: attachment.width,
      height: attachment.height, durationMilliseconds: attachment.durationMs,
      thumbnail: attachment.thumbnail, pointer: attachment.pointer, state: .remote)
  }
}

nonisolated extension Date {
  init(unixMilliseconds: Int64) {
    self.init(timeIntervalSince1970: Double(unixMilliseconds) / 1_000)
  }
}
