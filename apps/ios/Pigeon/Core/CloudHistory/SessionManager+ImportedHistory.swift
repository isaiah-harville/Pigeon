import Foundation
import PigeonClientSDK

/// Messages that reached history from another of the user's devices.
extension SessionManager {
  private static let readsBesideChats = 5

  /// Shows them. History is read beside the chats, which may change in the
  /// meantime, and then it is read again.
  func showImportedHistory() async throws {
    guard let history else { return }
    let engine = history.engine
    for _ in 0..<Self.readsBesideChats {
      guard persist() else { throw HistoryError.saveFailed }
      let shown = ShownChats(self)
      let contents = try await Task.detached { [names = contactNames] in
        try ChatHistory.read(from: engine, names: names)
      }.value
      guard self.history === history else { return }
      if shown == ShownChats(self) {
        try adopt(contents, in: history)
        return
      }
    }
    guard persist() else { throw HistoryError.saveFailed }
    try adopt(try ChatHistory.read(from: engine, names: contactNames), in: history)
  }

  private func adopt(_ contents: ChatHistory.Contents, in history: ChatHistory) throws {
    try history.follow(contents)
    conversationStore.reload(contents.direct)
    showGroups(contents)
    let shared = try history.sharedChats()
    for (id, messages) in contents.direct where !shared.contains(id) {
      let incoming = messages.filter { !$0.mine }
      try noteRead(
        .direct(id), all: incoming.map(\.date), here: incoming.contains(where: \.isFromHere),
        in: history)
    }
    for (id, entries) in contents.groups {
      let incoming = entries.filter { !$0.mine }
      try noteRead(
        .group(id), all: incoming.map(\.date), here: incoming.contains(where: \.isFromHere),
        in: history)
    }
    let chats = contents.direct.filter { !$0.value.isEmpty }
    activeConversationIDs.formUnion(contacts.map(\.id).filter { chats[$0] != nil })
    lookAgainForMissingFiles()
    guard persist() else { throw HistoryError.saveFailed }
    pruneMedia()
  }

  /// A file that the relay dropped may be in history by now.
  private func lookAgainForMissingFiles() {
    for (contactID, messages) in conversationStore.persistedConversations {
      for message in messages where message.attachments.contains(where: { $0.state == .missing }) {
        lookAgain(at: .direct(contactID: contactID, messageID: message.id))
      }
    }
    for (groupID, conversation) in groupConversations {
      for entry in conversation.messages
      where entry.attachments.contains(where: { $0.state == .missing }) {
        lookAgain(at: .group(groupID: groupID, entryID: entry.id))
      }
    }
  }

  private func lookAgain(at location: AttachmentLocation) {
    editAttachments(at: location) { list in
      for index in list.indices where list[index].state == .missing {
        list[index].state = .remote
      }
    }
  }

  /// A chat that got nothing on this phone was read elsewhere.
  private func noteRead(
    _ conversation: ConversationID, all incoming: [Date], here: Bool, in history: ChatHistory
  ) throws {
    let read = here ? try history.readUpTo(conversation) : incoming.max()
    if let read { conversationSettings.noteRead(conversation, upTo: read) }
  }
}

private extension HistoryRow {
  var isFromHere: Bool { !isFromElsewhere }
}

private struct ShownChats: Equatable {
  let names: [Data: String]
  let direct: [Data: [ChatMessage]]
  let groups: [Data: [GroupChatEntry]]

  init(_ session: SessionManager) {
    names = session.contactNames
    direct = session.conversationStore.persistedConversations
    groups = session.groupConversations.mapValues(\.messages)
  }
}
