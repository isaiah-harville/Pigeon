import Foundation
import PigeonClientSDK

/// What the user did on another of their devices.
nonisolated struct OwnDeviceEvent {
  /// The device's member id.
  let device: Data
  let chat: Data
  let action: OwnAction
}

/// Records it as the user's own. The client has already followed a decision
/// about a contact.
extension SessionManager {
  func record(_ event: OwnDeviceEvent) throws {
    switch event.action {
    case .accepted: try followAcceptance(of: event.chat)
    case .declined: try followDecline(of: event.chat)
    case .blocked(let name): try followBlock(of: event.chat, name: name)
    case .unblocked:
      let devices = devices(ofPerson: event.chat).adding([event.chat])
      blockedContacts.removeAll { devices.contains(where: $0.includes) }
    default:
      guard let contact = try contact(inChat: event.chat) else { return }
      try record(event.action, by: event.device, to: contact)
    }
    guard persist() else { throw HistoryError.saveFailed }
  }

  /// The contact of a chat. Someone the user added on another device is a
  /// contact of the client's before the app hears of them.
  private func contact(inChat id: Data) throws -> Contact? {
    if let contact = try named(id) { return contact }
    let devices = devices(ofPerson: id).adding([id])
    try adoptContacts { names in names.contains(where: devices.contains) }
    return try named(id)
  }

  /// The client renames a chat only once the contact's device has written, and
  /// what the user sends to the device's name reaches that device alone.
  private func named(_ person: Data) throws -> Contact? {
    guard let contact = contact(ofPerson: person) else { return nil }
    if person.isPersonID, !contact.id.isPersonID { try moveChat(from: contact.id, to: person) }
    return knownContact(person) ?? contact
  }

  /// The client can still lack the devices of someone accepted elsewhere, and
  /// then only knows the contact it made. The next event relies on the contact
  /// being accepted here too.
  private func followAcceptance(of id: Data) throws {
    if try contact(inChat: id) == nil { try adoptContacts { _ in true } }
    guard let engine, let contact = contact(ofPerson: id), let index = contactIndex(contact.id)
    else { return }
    contacts[index].follow(try devices(of: contact.id, in: engine))
  }

  private func adoptContacts(where isWanted: (_ names: [Data]) -> Bool) throws {
    guard let engine else { return }
    for state in try engine.contacts() where state.relationship != .incomingRequest {
      guard let chat = Data(hexEncoded: state.conversationId),
        let member = Data(hexEncoded: state.memberId), isWanted([chat, member]),
        knownContact(chat) == nil, knownContact(member) == nil, !isMine(member),
        !isBlocked(memberID: chat), !isBlocked(memberID: member)
      else { continue }
      var contact = Contact(state, id: chat)
      contact.follow([state])
      contacts.append(contact)
      try takeRestoredChat(for: chat)
      if conversationStore.lastNonSystem(for: chat) != nil { activeConversationIDs.insert(chat) }
    }
  }

  private func record(_ action: OwnAction, by device: Data, to contact: Contact) throws {
    switch action {
    case .message(let id, let text, _, let quote, let preview, let files):
      var message = ChatMessage(mine: true, text: text, delivery: .sent, system: false)
      message.replySnippet = quote
      message.linkPreview = preview.map { MessageLinkPreview($0, imageAttachmentIndex: nil) }
      message.attachments = files.map(MessageAttachment.init(received:))
      try add(message, as: id, by: device, to: contact)
    case .screenshotNotice(let id):
      let text = ChatMessage.screenshotNotice(mine: true, contactName: contact.displayName)
      try add(.ownNotice(.screenshot, text), as: id, by: device, to: contact)
    case .relayRecommendation(let id, let urls):
      let text = ChatMessage.sharedRelayNotice(mine: true, contactName: contact.displayName)
      var notice = ChatMessage.ownNotice(.relayRecommendation, text)
      notice.relayRecommendationURLs = RelaySettings.sanitizeSharedRelayURLs(urls)
      try add(notice, as: id, by: device, to: contact)
    case .messageEdited(_, let id, let text):
      try recordOwnEdit(of: id, text: text, by: device, to: contact)
    case .messageDeleted(_, let id): try recordOwnDeletion(of: id, by: device, to: contact)
    case .reaction(let wireID, let emoji):
      guard let id = messageID(wireID, in: contact, from: device) else { return }
      try change(messageID: id, wireID: wireID, contactID: contact.id) { message in
        if !message.deletedForEveryone { message.personalReaction = emoji }
      }
    case .read(let ids): noteRead(ids, in: contact)
    case .ephemeralChanged(let enabled):
      if contact.requestState == .none {
        applyEphemeral(enabled, for: contact.id, announce: true)
      } else {
        try history?.setEphemeral(ephemeralChatNames)
      }
    case .accepted, .declined, .blocked, .unblocked: return
    }
  }

  /// Without a row in history, nothing says that this device did not send the
  /// message, so it then has no delivery to follow.
  private func add(
    _ message: ChatMessage, as wireID: String, by device: Data, to contact: Contact
  ) throws {
    var message = message
    message.id = ChatMessage.historyID(applicationID: wireID, sender: device)
    guard !conversationStore.contains(messageID: message.id, for: contact.id) else { return }
    message = try held(message, as: wireID, with: contact.id, from: device)
    if message.kept == nil { message.delivery = nil }
    guard record(message, for: contact.id) else { throw HistoryError.saveFailed }
  }

  private func noteRead(_ wireIDs: [String], in contact: Contact) {
    let ids = Set(wireIDs.map { $0.lowercased() })
    let read = conversationStore.messages(for: contact.id).filter { message in
      !message.mine
        && !ids.isDisjoint(with: [
          message.wireID.lowercased(), message.id.uuidString.lowercased(),
        ])
    }
    noteReadElsewhere(.direct(contact.id), upTo: read.map(\.date).max())
  }

  private func followDecline(of id: Data) throws {
    guard let contact = contact(ofPerson: id), contact.requestState == .incoming else { return }
    guard forgetRequest(from: contact.id) else { throw HistoryError.saveFailed }
  }

  private func followBlock(of id: Data, name: String) throws {
    guard !isBlocked(memberID: id) else { return }
    let contact = contact(ofPerson: id)
    let blocked = BlockedContact(
      id: id, displayName: contact?.displayName ?? DisplayName.sanitize(name),
      devices: (contact?.devices ?? []).adding(devices(ofPerson: id)).filter { $0 != id })
    guard forget(contact?.id ?? id, as: blocked) else {
      throw HistoryError.saveFailed
    }
  }
}

nonisolated extension ChatMessage {
  static func ownNotice(_ event: ChatSystemEvent, _ text: String) -> ChatMessage {
    var message = ChatMessage(mine: true, text: text, delivery: .sent, system: true)
    message.event = event
    return message
  }
}
