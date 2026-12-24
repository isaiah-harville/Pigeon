import Foundation
import PigeonClientSDK

extension SessionManager {
  static let maximumGroupMembers = 128
  static let localGroupEntryPrefix = "local-"

  enum GroupMessagingError: Error, Equatable {
    case invalidMessage
    case inactiveGroup
    case unavailable
  }

  /// The engine while it may be used, for calls whose failure the caller shows.
  func requireEngine() throws -> any MessagingClientProtocol {
    guard let engine, !isIdentityMoveFrozen, isPersistenceHealthy else {
      throw GroupMessagingError.unavailable
    }
    return engine
  }

  func sendGroupMessage(
    _ text: String, in group: ChatGroup, replyToMessageID: String?,
    linkPreview: MessageLinkPreview?
  ) throws {
    let hasText = !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    guard hasText, !MessageText.isTooLong(text)
    else { throw GroupMessagingError.invalidMessage }
    guard group.isActive(for: myID) else { throw GroupMessagingError.inactiveGroup }
    _ = try requireEngine()
    stopTyping(in: .group(group.groupID))
    let entry = try recordOutgoing(
      text, in: group.groupID, replyToMessageID: replyToMessageID, linkPreview: linkPreview,
      attachments: [])
    do {
      try handGroupEntry(entry.id, in: group.groupID)
    } catch {
      groupConversations[group.groupID]?.messages.removeAll { $0.id == entry.id }
      persist()
      throw error
    }
  }

  /// Saves a message under a local id until the engine names it, so a crash in
  /// between cannot lose what the user sent.
  func recordOutgoing(
    _ text: String, in groupID: Data, replyToMessageID: String?,
    linkPreview: MessageLinkPreview?, attachments: [MessageAttachment]
  ) throws -> GroupChatEntry {
    var entry = GroupChatEntry(
      id: Self.localGroupEntryPrefix + UUID().uuidString.lowercased(), sender: myID, mine: true,
      content: .message(text, replyToMessageID: replyToMessageID))
    entry.delivery = GroupDeliverySummary(state: .sending, deliveredCount: 0, intendedCount: 0)
    entry.linkPreview = linkPreview
    entry.attachments = attachments
    groupConversations[groupID, default: GroupConversation(id: groupID)].messages.append(entry)
    guard persist() else { throw HistoryError.saveFailed }
    return entry
  }

  /// Sends a local entry and gives it the engine's id, in place. The local id
  /// names the call, so a repeat after a crash sends nothing twice.
  func handGroupEntry(_ localID: String, in groupID: Data) throws {
    guard let entry = groupConversations[groupID]?.messages.first(where: { $0.id == localID }),
      case .message(let text, let replyTo) = entry.content
    else { return }
    let sentID = try requireEngine().sendGroupMessage(
      groupId: groupID.hexEncoded, text: text, attachments: try entry.attachments.forEngine(),
      linkPreview: entry.linkPreview?.forEngine, replyTo: replyTo,
      id: String(localID.dropFirst(Self.localGroupEntryPrefix.count)))
    groupConversations[groupID]?.renameEntry(localID, to: sentID)
    echoes[groupID, default: []].insert(sentID)
    guard persist() else { throw HistoryError.saveFailed }
  }

  /// Finishes what a crash left between saving a group message and learning
  /// its id. One the engine refuses shows as not sent.
  func finishGroupSends() throws {
    for (groupID, conversation) in groupConversations {
      for entry in conversation.messages
      where entry.id.hasPrefix(Self.localGroupEntryPrefix) && entry.delivery?.state == .sending {
        do {
          try handGroupEntry(entry.id, in: groupID)
        } catch HistoryError.saveFailed {
          throw HistoryError.saveFailed
        } catch {
          failGroupUpload(entryID: entry.id, groupID: groupID)
        }
      }
    }
  }
}

extension GroupConversation {
  mutating func renameEntry(_ localID: String, to id: String) {
    guard let index = messages.firstIndex(where: { $0.id == localID }) else { return }
    guard !messages.contains(where: { $0.id == id }) else {
      messages.remove(at: index)
      return
    }
    messages[index] = messages[index].named(id)
  }
}

nonisolated extension GroupChatEntry {
  func named(_ id: String) -> GroupChatEntry {
    var copy = GroupChatEntry(id: id, sender: sender, mine: mine, content: content)
    copy.date = date
    copy.delivery = delivery
    copy.reactions = reactions
    copy.linkPreview = linkPreview
    copy.edits = edits
    copy.readers = readers
    copy.attachments = attachments
    return copy
  }
}
