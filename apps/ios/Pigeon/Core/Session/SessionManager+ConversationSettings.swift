import Foundation

extension SessionManager {
  func isMuted(_ conversation: ConversationID) -> Bool {
    conversationSettings.isMuted(conversation, at: Date())
  }

  func mutedUntil(_ conversation: ConversationID) -> Date? {
    guard isMuted(conversation) else { return nil }
    return conversationSettings[conversation].mutedUntil
  }

  func mute(_ conversation: ConversationID, for duration: MuteDuration) {
    conversationSettings.mute(conversation, for: duration, now: Date())
    persist()
  }

  func unmute(_ conversation: ConversationID) {
    conversationSettings.unmute(conversation)
    persist()
  }

  func unreadCount(_ conversation: ConversationID) -> Int {
    conversationSettings[conversation].unreadCount(incomingDates: incomingDates(conversation))
  }

  func markRead(_ conversation: ConversationID) {
    if conversationSettings.markRead(
      conversation, incomingDates: incomingDates(conversation), now: Date())
    {
      persist()
    }
  }

  /// The user read up to `date` on another device. A mark they set by hand goes
  /// with the last unread message.
  func noteReadElsewhere(_ conversation: ConversationID, upTo date: Date?) {
    guard let date else { return }
    conversationSettings.noteRead(conversation, upTo: date)
    let settings = conversationSettings[conversation]
    guard settings.markedUnread,
      !incomingDates(conversation).contains(where: { $0 > settings.lastReadAt ?? .distantPast })
    else { return }
    conversationSettings.clearUnreadMark(conversation)
  }

  func markUnread(_ conversation: ConversationID) {
    conversationSettings.markUnread(conversation)
    persist()
  }

  func openConversation(_ conversation: ConversationID) {
    presenter.activeConversation = conversation
    markDisplayed(conversation)
  }

  func closeConversation(_ conversation: ConversationID) {
    stopTyping(in: conversation)
    guard presenter.activeConversation == conversation else { return }
    markRead(conversation)
    presenter.activeConversation = nil
  }

  /// Called after an incoming message is durably recorded. A chat on screen is
  /// read at once; any other raises a banner or notification unless muted. An
  /// archived chat returns to the list unless it is muted.
  func announceIncoming(_ conversation: ConversationID, title: String, body: String) {
    if isArchived(conversation), !isMuted(conversation) {
      setArchived(false, conversation)
    }
    if presenter.isReading(conversation) {
      markDisplayed(conversation)
      return
    }
    presenter.notifyIncoming(
      conversation, title: title, body: body, muted: isMuted(conversation))
  }

  func announceGroupMessage(_ entryID: String, in groupID: Data) {
    guard let entry = groupConversations[groupID]?.messages.first(where: { $0.id == entryID }),
      case .message(let text, _) = entry.content, !isFromBlockedMember(entry)
    else { return }
    let name = groups.first { $0.groupID == groupID }?.name ?? "Group"
    if let senderIdentity = entry.sender {
      clearTyping(from: senderIdentity, in: .group(groupID))
    }
    let sender = entry.sender.map(groupMemberName) ?? "Someone"
    announceIncoming(
      .group(groupID), title: name,
      body: "\(sender): \(entry.attachments.previewLine(text: text))")
  }

  func readActiveConversation() {
    guard let active = presenter.activeConversation, presenter.isAppActive else { return }
    markDisplayed(active)
  }

  func incomingDates(_ conversation: ConversationID) -> [Date] {
    switch conversation {
    case .direct(let id):
      return conversationStore.messages(for: id).filter { !$0.mine && !$0.system }.map(\.date)
    case .group(let id):
      return (groupConversations[id]?.messages ?? []).compactMap { entry in
        guard !entry.mine, case .message = entry.content, !isFromBlockedMember(entry) else {
          return nil
        }
        return entry.date
      }
    }
  }

  /// The newest incoming message in every chat, for seeding read markers when a
  /// store from before them loads.
  func latestIncomingDates() -> [ConversationID: Date] {
    var latest: [ConversationID: Date] = [:]
    let ids =
      conversationStore.conversations.keys.map(ConversationID.direct)
      + groupConversations.keys.map(ConversationID.group)
    for id in ids {
      if let date = incomingDates(id).max() { latest[id] = date }
    }
    return latest
  }
}
