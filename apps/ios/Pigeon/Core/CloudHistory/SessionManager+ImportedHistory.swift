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
    for (id, messages) in contents.direct {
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
    guard persist() else { throw HistoryError.saveFailed }
    pruneMedia()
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
  var isFromHere: Bool { kept?.isFromElsewhere != true }
}

private struct ShownChats: Equatable {
  let direct: [Data: [ChatMessage]]
  let groups: [Data: [GroupChatEntry]]

  init(_ session: SessionManager) {
    direct = session.conversationStore.persistedConversations
    groups = session.groupConversations.mapValues(\.messages)
  }
}
