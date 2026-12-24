import Foundation
import PigeonClientSDK

/// History files every chat with a person under that person as soon as any of
/// the user's devices learns which devices are theirs. The app moves a chat
/// only when its own client says so. Until then each message stands in the
/// chat of the contact that the app still has.
nonisolated struct PersonChats {
  private(set) var messages: [Data: [HistoryMessage]] = [:]
  /// Who history files a chat of the app under, for each that it moved.
  private(set) var persons: [Data: Data] = [:]

  /// `notes` name the chats this phone filed something in, by their ids.
  init(
    of engine: any MessagingClientProtocol, names: ChatNames, notes: [Data: Set<String>]
  ) throws {
    let contacts = Set(names.contacts.keys)
    let filed = try engine.historyConversations()
    let devices = try Self.devices(
      among: contacts.union(notes.keys), filed: Set(filed), in: engine)
    for (person, chats) in devices { for chat in chats { persons[chat] = person } }
    for conversation in filed {
      guard case .direct(let id) = ConversationID(conversation) else { continue }
      let rows = try engine.historyMessages(conversation: conversation, before: nil, limit: .max)
      let theirs = (devices[id] ?? []).sorted { $0.lexicographicallyPrecedes($1) }
      let main =
        contacts.contains(id)
        ? id : theirs.first(where: contacts.contains) ?? names.devices[id] ?? id
      for row in rows {
        messages[Self.chat(of: row, among: theirs, notes: notes) ?? main, default: []].append(row)
      }
    }
  }

  private static func chat(
    of row: HistoryMessage, among devices: [Data], notes: [Data: Set<String>]
  ) -> Data? {
    guard !devices.isEmpty, let sender = Data(hexEncoded: row.message.sender) else { return nil }
    let id = ChatMessage.historyID(applicationID: row.message.messageId, sender: sender)
    let noted = devices.first { notes[$0]?.contains(id.uuidString) == true }
    return noted ?? (devices.contains(sender) ? sender : nil)
  }

  /// Those of `chats` that history holds as one with another of them.
  static func shared(
    among chats: Set<Data>, in engine: any MessagingClientProtocol
  ) throws -> Set<Data> {
    let filed = Set(try engine.historyConversations())
    return try devices(among: chats, filed: filed, in: engine).reduce(into: []) { shared, entry in
      let one = Set(entry.value).union(chats.contains(entry.key) ? [entry.key] : [])
      if one.count > 1 { shared.formUnion(one) }
    }
  }

  /// The person history files a device's chat under, once it knows of another.
  static func person(
    with device: Data, in engine: any MessagingClientProtocol
  ) throws -> Data? {
    let filed = Set(try engine.historyConversations())
    return try devices(among: [device], filed: filed, in: engine).first?.key
  }

  /// The devices whose chats history has under a person, by person id.
  private static func devices(
    among chats: Set<Data>, filed: Set<HistoryConversation>, in engine: any MessagingClientProtocol
  ) throws -> [Data: [Data]] {
    guard filed.contains(where: \.isWithPerson) else { return [:] }
    var devices: [Data: [Data]] = [:]
    for device in chats where !device.isPersonID {
      let chat = ConversationID.direct(device).inHistory
      guard !filed.contains(chat),
        let current = try engine.historyMessages(conversation: chat, before: nil, limit: 1)
          .first?.conversation,
        case .direct(let person) = ConversationID(current), person != device
      else { continue }
      devices[person, default: []].append(device)
    }
    return devices
  }
}

nonisolated private extension HistoryConversation {
  var isWithPerson: Bool {
    if case .direct(.account) = self { return true }
    return false
  }
}
