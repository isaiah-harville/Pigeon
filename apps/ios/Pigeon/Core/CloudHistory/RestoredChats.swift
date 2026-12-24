import Foundation
import PigeonClientSDK

/// Someone the user's other devices knew. History never says that anyone was
/// verified, and neither does this.
struct RestoredPerson: Equatable {
  let name: String
  let card: ContactCard?
  let isBlocked: Bool
}

/// The names of chats that came from the user's other devices.
struct RestoredNames: Equatable {
  var people: [Data: RestoredPerson] = [:]
  var groups: [Data: String] = [:]

  init() {}

  init(_ contents: ChatHistory.Contents) {
    groups = contents.groupNames.mapValues(DisplayName.sanitize)
    for contact in contents.people {
      guard case .direct(let id) = ConversationID(.direct(person: contact.person)) else { continue }
      people[id] = RestoredPerson(
        name: DisplayName.sanitize(contact.name),
        card: try? ContactCard(bytes: contact.card), isBlocked: contact.blocked)
    }
    for (device, person) in contents.persons where people[device] == nil {
      people[device] = people[person]
    }
  }
}

/// A chat to read. It has nobody to write to: a restore brings no contact and
/// no membership.
struct RestoredChat: Identifiable, Equatable {
  let conversation: ConversationID
  let name: String
  let card: ContactCard?
  let lastLine: String
  let date: Date
  /// The person wrote to this phone, and the user has not answered yet.
  var hasRequest = false

  var id: String { conversation.storageKey }
}

extension SessionManager {
  var restoredChats: [RestoredChat] {
    (restoredDirectChats + restoredGroupChats).sorted { $0.date > $1.date }
  }

  func restoredChat(_ conversation: ConversationID) -> RestoredChat? {
    restoredChats.first { $0.conversation == conversation }
  }

  private var restoredDirectChats: [RestoredChat] {
    let requests = Set(incomingMessageRequests.map(\.id))
    let known = Set(contacts.map(\.id)).subtracting(requests)
      .union(blockedContacts.map(\.id))
    return conversationStore.persistedConversations.compactMap { id, messages in
      let person = restoredNames.people[id]
      guard !known.contains(id), person?.isBlocked != true,
        let last = messages.last(where: \.isFromElsewhere)
      else { return nil }
      return RestoredChat(
        conversation: .direct(id), name: restoredName(of: id), card: person?.card,
        lastLine: last.listPreview, date: last.date,
        hasRequest: requests.contains(id))
    }
  }

  private var restoredGroupChats: [RestoredChat] {
    let known = Set(groups.map(\.groupID))
    return groupConversations.compactMap { id, conversation in
      guard !known.contains(id), let last = conversation.messages.last,
        conversation.messages.contains(where: \.isFromElsewhere)
      else { return nil }
      return RestoredChat(
        conversation: .group(id), name: restoredNames.groups[id] ?? "Group", card: nil,
        lastLine: groupLine(last, in: id)?.preview ?? "Group membership updated", date: last.date)
    }
  }

  private func groupLine(_ entry: GroupChatEntry, in groupID: Data) -> RestoredLine? {
    RestoredLine(entry, in: groupID, of: self)
  }

  func restoredLines(in conversation: ConversationID) -> [RestoredLine] {
    switch conversation {
    case .direct(let id):
      conversationStore.messages(for: id).filter { !$0.system && $0.isFromElsewhere }
        .map { RestoredLine($0, with: id) }
    case .group(let id):
      (groupConversations[id]?.messages ?? [])
        .filter { !isFromBlockedMember($0) && !wasBlocked($0.sender) }
        .compactMap { groupLine($0, in: id) }
    }
  }

  private func wasBlocked(_ sender: Data?) -> Bool {
    sender.flatMap { restoredNames.people[$0] }?.isBlocked == true
  }

  func restoredName(of memberID: Data) -> String {
    let name = restoredNames.people[memberID]?.name ?? ""
    return name.isEmpty ? "Member \(memberID.prefix(3).hexEncoded)" : name
  }

  /// Sends the person a message request. The old messages then stand in the
  /// chat with them.
  func addContact(from chat: RestoredChat) -> Bool {
    guard let card = chat.card else { return false }
    return addContact(card, admission: .outgoingRequest)
  }

  func deleteRestoredChat(_ conversation: ConversationID) {
    switch conversation {
    case .direct(let id):
      guard clearMessages(in: conversation) else { return }
      conversationStore.clear(contactID: id)
      conversationSettings.remove(conversation)
      if persist() { pruneMedia() }
    case .group(let id): clearGroupHistory(id)
    }
  }

  /// The devices that lose what the user deletes here.
  var deletionReach: String {
    switch cloudHistory?.settings {
    case let settings? where settings.mode == .on:
      "this iPhone, iCloud, and your other devices"
    case let settings? where settings.wasOn:
      "this iPhone, and from iCloud and your other devices if you turn iCloud history back on"
    default: "this iPhone"
    }
  }
}

nonisolated extension HistoryRow {
  var isFromElsewhere: Bool { kept?.isFromElsewhere == true }
}

/// One line of a restored chat.
struct RestoredLine: Identifiable, Equatable {
  let id: String
  let mine: Bool
  let date: Date
  /// Nil in a 1:1 chat, where only one other person writes.
  var sender: String?
  var text = ""
  var quote: String?
  var linkPreview: MessageLinkPreview?
  var attachments: [MessageAttachment] = []
  let location: AttachmentLocation
  var reactions: [String] = []
  var isEdited = false
  var isDeleted = false

  var preview: String {
    if isDeleted { return ChatMessage.deletedForEveryoneText }
    return (mine ? "You: " : "") + attachments.previewLine(text: text)
  }
}

extension RestoredLine {
  init(_ message: ChatMessage, with contactID: Data) {
    self.init(
      id: message.id.uuidString, mine: message.mine, date: message.displayDate,
      text: message.text, quote: message.replySnippet, linkPreview: message.linkPreview,
      attachments: message.attachments,
      location: .direct(contactID: contactID, messageID: message.id),
      reactions: [message.personalReaction].compactMap(\.self) + message.otherReactions,
      isEdited: message.isEdited, isDeleted: message.deletedForEveryone)
  }

  /// Nil for what is not a message, such as who joined.
  init?(_ entry: GroupChatEntry, in groupID: Data, of session: SessionManager) {
    let location = AttachmentLocation.group(groupID: groupID, entryID: entry.id)
    let sender = entry.mine ? nil : entry.sender.map(session.groupMemberName)
    switch entry.content {
    case .message(let text, let replyID):
      self.init(
        id: entry.id, mine: entry.mine, date: entry.date, sender: sender, text: text,
        quote: replyID.map { session.groupQuote($0, in: groupID) ?? "Message unavailable" },
        linkPreview: entry.linkPreview, attachments: entry.attachments, location: location,
        reactions: entry.reactions.values.sorted(), isEdited: entry.edits != nil)
    case .deletedForEveryone:
      self.init(
        id: entry.id, mine: entry.mine, date: entry.date, sender: sender, location: location,
        isDeleted: true)
    case .deleted, .status, .securityWarning: return nil
    }
  }
}
