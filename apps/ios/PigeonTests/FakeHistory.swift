import Foundation
import PigeonClientSDK

@testable import Pigeon

/// The message history of one fake engine, with the client's own rule for
/// changes.
nonisolated struct FakeHistory {
  private(set) var messages: [HistoryMessage] = []
  var notes: [HistoryNote] = []
  var ephemeral: Set<HistoryConversation> = []
  private var persons: [String: String] = [:]
  var people: [HistoryContact] = []
  /// Up to when the user read each person's chats, on any device.
  var readUpTo: [HistoryConversation: Int64] = [:]
  /// The user's devices, when there are several.
  var ownDevices: Set<String> = []
  private(set) var removed: Set<HistoryMessageRef> = []
  /// What this client sent to groups and no relay has returned yet.
  private var unechoed: [EventBody] = []

  mutating func importAll(_ history: HistoryImport) {
    messages += history.messages.map { imported in
      HistoryMessage(
        message: imported.message, conversation: imported.conversation, mine: imported.mine,
        recordedAtMs: imported.recordedAtMs, sentAtMs: imported.sentAtMs, body: imported.body,
        reactions: imported.reactions, origin: .thisDevice, position: Data())
    }
    removed.formUnion(history.removed)
    ephemeral = Set(history.ephemeral)
    change(put: history.notes, deleted: [])
  }

  mutating func change(put: [HistoryNote], deleted: [HistoryNoteRef]) {
    for note in deleted {
      notes.removeAll { $0.conversation == note.conversation && $0.id == note.id }
    }
    for note in put {
      if let index = notes.firstIndex(where: { filed in
        filed.conversation == note.conversation && filed.id == note.id
      }) {
        notes[index] = note
      } else {
        notes.append(note)
      }
    }
  }

  /// Files what `device` wrote and was sent under `person`. Notes stay.
  mutating func link(_ device: String, to person: String) {
    persons[device] = person
    for index in messages.indices
    where messages[index].conversation == .direct(person: .device(memberId: device)) {
      messages[index].conversation = .direct(person: .account(accountId: person))
    }
  }

  /// A chat under every name it had.
  func name(of conversation: HistoryConversation) -> HistoryConversation {
    guard case .direct(.device(let device)) = conversation, let person = persons[device] else {
      return conversation
    }
    return .direct(person: .account(accountId: person))
  }

  private func chat(with recipient: String) -> HistoryConversation {
    Data(hexEncoded: recipient)?.isPersonID == true
      ? .direct(person: .account(accountId: recipient))
      : name(of: .direct(person: .device(memberId: recipient)))
  }

  /// Files a message that another of the user's devices synced.
  mutating func sync(_ text: String, from sender: String, in chat: HistoryConversation, me: String)
  {
    let now = Int64(Date().timeIntervalSince1970 * 1_000)
    messages.append(HistoryMessage(
      message: HistoryMessageRef(groupId: nil, sender: sender, messageId: UUID().uuidString),
      conversation: name(of: chat), mine: sender == me, recordedAtMs: now, sentAtMs: now,
      body: .text(
        text: text, earlier: [], reply: nil, linkPreview: nil, previewImage: nil, attachments: []),
      reactions: [], origin: .store, position: Data()))
  }

  mutating func delete(_ message: HistoryMessageRef) {
    messages.removeAll { $0.message == message }
    removed.insert(message)
  }

  mutating func clear(_ conversation: HistoryConversation) {
    let chat = name(of: conversation)
    for message in messages where message.conversation == chat { delete(message.message) }
    notes = notes.filter { name(of: $0.conversation) != chat }
  }

  func message(_ message: HistoryMessageRef) -> HistoryMessage? {
    messages.first { $0.message == message }
  }

  mutating func awaitEcho(_ body: EventBody) { unechoed.append(body) }

  mutating func recordEchoes(me: String) {
    for body in unechoed { record(body, me: me, chat: nil) }
    unechoed = []
  }

  /// `chat` is the contact a 1:1 message of this client's went to.
  mutating func record(_ body: EventBody, me: String, chat: String?) {
    let now = Int64(Date().timeIntervalSince1970 * 1_000)
    func direct(_ from: ContactRef, _ id: String) -> (HistoryMessageRef, HistoryConversation) {
      (
        HistoryMessageRef(groupId: nil, sender: from.memberId, messageId: id),
        self.chat(with: chat ?? from.memberId)
      )
    }
    func text(
      _ text: String, _ reply: HistoryReply?, _ preview: LinkPreview?, _ files: [Attachment]
    ) -> HistoryBody {
      .text(
        text: text, earlier: [], reply: reply, linkPreview: preview, previewImage: nil,
        attachments: files)
    }
    switch body {
    case .message(let from, let id, let words, _, let sentAt, let quote, let preview, let files):
      let reply = quote.map { HistoryReply(messageId: "", quote: $0) }
      let (name, chat) = direct(from, id)
      add(name, chat, me, now, sentAt, text(words, reply, preview, files))
    case .screenshotNotice(let from, let id):
      let (name, chat) = direct(from, id)
      add(name, chat, me, now, 0, .screenshot)
    case .relayRecommendation(let from, let id, let urls):
      let (name, chat) = direct(from, id)
      add(name, chat, me, now, 0, .relaysShared(urls: urls))
    case .messageEdited(let from, _, let id, let words):
      edit(nil, id, words, by: from.memberId, now)
    case .messageDeleted(let from, _, let id): deleteForEveryone(nil, id, by: from.memberId, now)
    case .reaction(let from, let id, let emoji): react(nil, id, emoji, by: from.memberId, me)
    case .groupMessage(let group, let from, let id, let words, let target, let preview, let files):
      add(
        HistoryMessageRef(groupId: group, sender: from.memberId, messageId: id),
        .group(groupId: group), me, now, 0,
        text(words, target.map { HistoryReply(messageId: $0, quote: "") }, preview, files))
    case .groupMessageEdited(let group, let from, _, let id, let words):
      edit(group, id, words, by: from.memberId, now)
    case .groupMessageDeleted(let group, let from, _, let id):
      deleteForEveryone(group, id, by: from.memberId, now)
    case .groupReaction(let group, let from, let id, let emoji):
      react(group, id, emoji, by: from.memberId, me)
    case .person(.ownDevice(let device, let chat, let action)):
      record(action, by: device, in: self.chat(with: chat), me: me)
    default: break
    }
  }

  private mutating func record(
    _ action: OwnAction, by device: String, in chat: HistoryConversation, me: String
  ) {
    let now = Int64(Date().timeIntervalSince1970 * 1_000)
    switch action {
    case .message(let id, let text, let sentAt, let quote, let preview, let files):
      add(
        HistoryMessageRef(groupId: nil, sender: device, messageId: id), chat, me, now, sentAt,
        .text(
          text: text, earlier: [], reply: quote.map { HistoryReply(messageId: "", quote: $0) },
          linkPreview: preview, previewImage: nil, attachments: files))
    case .messageEdited(_, let id, let words): edit(nil, id, words, by: device, now)
    case .messageDeleted(_, let id): deleteForEveryone(nil, id, by: device, now)
    case .reaction(let id, let emoji): react(nil, id, emoji, by: device, me)
    default: break
    }
  }

  private mutating func add(
    _ name: HistoryMessageRef, _ conversation: HistoryConversation, _ me: String, _ now: Int64,
    _ sentAt: Int64, _ body: HistoryBody
  ) {
    guard !ephemeral.contains(conversation), !removed.contains(name), message(name) == nil
    else { return }
    messages.append(HistoryMessage(
      message: name, conversation: conversation,
      mine: name.sender == me || ownDevices.contains(name.sender),
      recordedAtMs: now, sentAtMs: sentAt, body: body, reactions: [], origin: .thisDevice,
      position: Data()))
  }

  private func index(_ group: String?, _ id: String) -> Int? {
    messages.firstIndex { $0.message.groupId == group && $0.message.messageId == id }
  }

  private func allowed(
    _ change: MessageChangeKind, _ message: HistoryMessage, by changer: String, _ now: Int64
  ) -> Bool {
    MessageChangeRule.allows(
      change,
      original: OriginalMessageView(
        sender: Data(hexEncoded: message.message.sender) ?? Data(),
        receivedAtMs: UInt64(message.recordedAtMs), deleted: message.body == .deleted,
        hasAttachments: false),
      by: Data(hexEncoded: changer) ?? Data(), at: Date(unixMilliseconds: now))
  }

  private mutating func edit(
    _ group: String?, _ id: String, _ words: String, by changer: String, _ now: Int64
  ) {
    guard let index = index(group, id),
      case .text(let before, let earlier, let reply, let preview, let image, let files) =
        messages[index].body,
      allowed(.edit(emptyText: words.isEmpty), messages[index], by: changer, now)
    else { return }
    messages[index].body = .text(
      text: words, earlier: earlier + [before], reply: reply, linkPreview: preview,
      previewImage: image, attachments: files)
  }

  private mutating func deleteForEveryone(
    _ group: String?, _ id: String, by changer: String, _ now: Int64
  ) {
    guard let index = index(group, id), allowed(.delete, messages[index], by: changer, now)
    else { return }
    messages[index].body = .deleted
    messages[index].reactions = []
  }

  private mutating func react(
    _ group: String?, _ id: String, _ emoji: String?, by member: String, _ me: String
  ) {
    guard let index = index(group, id), messages[index].body != .deleted else { return }
    messages[index].reactions.removeAll { $0.from == member }
    guard let emoji else { return }
    messages[index].reactions.append(
      HistoryReaction(from: member, mine: member == me || ownDevices.contains(member), emoji: emoji)
    )
  }
}
