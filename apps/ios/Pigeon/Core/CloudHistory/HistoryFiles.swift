import Foundation
import PigeonClientSDK

/// Which attachment of which message in history a file is.
nonisolated struct HistoryFilePlace: Sendable {
  let message: HistoryMessageRef
  let index: UInt32
  let isFromElsewhere: Bool
}

/// A photo or file on this phone that history has no copy of yet.
nonisolated struct FileForHistory: Sendable {
  let attachment: MessageAttachment
  let location: AttachmentLocation
  let place: HistoryFilePlace
}

nonisolated struct HistoryFileSize: Equatable {
  let inICloud: UInt64
  let onPhone: UInt64
}

nonisolated extension HistoryRow {
  func filesForHistory(at location: AttachmentLocation) -> [FileForHistory] {
    guard let kept, !kept.differs else { return [] }
    return zip(attachments, UInt32(0)...).compactMap { attachment, index in
      guard attachment.state == .stored, attachment.pointer != nil, !attachment.isInHistory
      else { return nil }
      return FileForHistory(
        attachment: attachment, location: location,
        place: HistoryFilePlace(
          message: kept.message, index: index, isFromElsewhere: kept.isFromElsewhere))
    }
  }

  func historyPlace(of attachmentID: String) -> HistoryFilePlace? {
    guard let kept, !kept.differs,
      let index = attachments.firstIndex(where: { $0.id == attachmentID })
    else { return nil }
    return HistoryFilePlace(
      message: kept.message, index: UInt32(index), isFromElsewhere: kept.isFromElsewhere)
  }
}

extension SessionManager {
  /// Nothing sent here in an ephemeral chat is among them, because history
  /// holds none of those messages.
  var filesForHistory: [FileForHistory] {
    let direct = conversationStore.persistedConversations.flatMap { contactID, messages in
      messages.flatMap { message in
        message.filesForHistory(at: .direct(contactID: contactID, messageID: message.id))
      }
    }
    let grouped = groupConversations.flatMap { groupID, conversation in
      conversation.messages.flatMap { entry in
        entry.filesForHistory(at: .group(groupID: groupID, entryID: entry.id))
      }
    }
    return direct + grouped
  }

  /// What turning iCloud history on copies. All files go to iCloud, also those
  /// that went there before, and this phone copies those history lacks.
  var historyFileSize: HistoryFileSize {
    let messages = conversationStore.persistedConversations.values.joined()
      .filter { $0.kept?.differs == false }.flatMap(\.attachments)
    let entries = groupConversations.values.flatMap(\.messages)
      .filter { $0.kept?.differs == false }.flatMap(\.attachments)
    let files = (messages + entries).filter { file in
      file.pointer != nil && (file.isInHistory || file.state == .stored)
    }
    return HistoryFileSize(
      inICloud: files.reduce(0) { $0 + $1.size },
      onPhone: files.filter { !$0.isInHistory }.reduce(0) { $0 + $1.size })
  }

  func historyPlace(
    of attachment: MessageAttachment, at location: AttachmentLocation
  ) -> HistoryFilePlace? {
    switch location {
    case .direct(let contactID, let messageID):
      conversationStore.message(id: messageID, for: currentChatID(contactID))?
        .historyPlace(of: attachment.id)
    case .group(let groupID, let entryID):
      groupConversations[groupID]?.messages.first { $0.id == entryID }?
        .historyPlace(of: attachment.id)
    }
  }

  func markInHistory(_ attachmentIDs: Set<String>, at location: AttachmentLocation) {
    editAttachments(at: location) { list in
      for index in list.indices where attachmentIDs.contains(list[index].id) {
        list[index].isInHistory = true
      }
    }
  }
}

nonisolated extension CloudHistory {
  /// Room that stays free on the phone, so that messages can still be saved.
  static let reserve: UInt64 = 500 * 1_024 * 1_024
}

/// Files follow the messages, a few at a time, so that a new message never
/// waits for a long upload.
extension CloudHistory {
  struct FileProgress: Equatable {
    var done = 0
    var total: Int
  }

  private static let filesTogether = 20
  private static let bytesTogether: UInt64 = 20 * 1_024 * 1_024

  /// Returns whether history has more files to send than before.
  func keepSomeFiles(with client: MessagingClient) async throws -> Bool {
    guard let session, let media = session.mediaStore else { return false }
    let waiting = session.filesForHistory.filter { !skippedFiles.contains($0.attachment.id) }
    guard !waiting.isEmpty else {
      files = nil
      return false
    }
    let done = files?.done ?? 0
    files = FileProgress(done: done, total: done + waiting.count)
    let transfer = EngineTransfer(engine: client, store: media) { _ in }
    var bytes: UInt64 = 0
    var kept = 0
    for file in waiting.prefix(Self.filesTogether) {
      guard bytes < Self.bytesTogether, isSyncing(with: client) else { break }
      guard hasRoom(for: file.attachment.size) else {
        problem = .phoneFull
        break
      }
      do {
        try await transfer.keep(file.attachment, at: file.place)
        session.markInHistory([file.attachment.id], at: file.location)
        kept += 1
      } catch  where Self.concernsOnlyTheFile(error) {
        skippedFiles.insert(file.attachment.id)
      }
      bytes += file.attachment.size
      files?.done += 1
    }
    guard kept == 0 || session.persist() else { throw HistoryError.saveFailed }
    return kept > 0 || (problem != .phoneFull && isSyncing(with: client))
  }

  private static func concernsOnlyTheFile(_ error: any Error) -> Bool {
    switch error {
    case is MediaStoreError, MessagingError.Unknown, MessagingError.Invalid: true
    default: false
    }
  }

  /// The copy and the file it is made from are on the phone at the same time.
  private func hasRoom(for bytes: UInt64) -> Bool {
    freeBytes().map { $0 >= Self.reserve + 2 * bytes } ?? true
  }

  nonisolated static func freeBytesOnPhone() -> UInt64? {
    let values = try? URL.applicationSupportDirectory
      .resourceValues(forKeys: [.volumeAvailableCapacityKey])
    return values?.volumeAvailableCapacity.map { UInt64(max(0, $0)) }
  }
}
