import Foundation

enum HistoryError: Error {
  /// The store refused the write, so the event must be handed over again.
  case saveFailed
}

/// Records what happened in groups. Events are saved before this returns, and
/// one already recorded changes nothing.
extension SessionManager {
  struct GroupHistoryEvent {
    let id: String
    let groupID: Data
    let event: GroupChatEvent
  }

  func record(_ events: [GroupHistoryEvent]) throws {
    var candidate = groupConversations
    var arrivals: [(groupID: Data, entryID: String)] = []
    for event in events {
      if case .typing = event.event { continue }
      if let entryID = reduce(event, into: &candidate) { arrivals.append((event.groupID, entryID)) }
    }
    if candidate != groupConversations {
      groupConversations = candidate
      guard persist() else { throw HistoryError.saveFailed }
      if events.contains(where: \.isDeletion) { pruneMedia() }
    }
    for arrival in arrivals { announceGroupMessage(arrival.entryID, in: arrival.groupID) }
    showTyping(events)
  }

  private func showTyping(_ events: [GroupHistoryEvent]) {
    for event in events {
      guard case .typing(let isTyping, let member) = event.event else { continue }
      receiveTyping(isTyping, from: member, in: .group(event.groupID))
    }
  }

  /// Returns the id of a message from someone else that this event adds for
  /// the first time, so it can be announced after the save.
  private func reduce(
    _ event: GroupHistoryEvent, into candidate: inout [Data: GroupConversation]
  ) -> String? {
    var conversation = candidate[event.groupID] ?? GroupConversation(id: event.groupID)
    let isNew = !conversation.hasProcessed(event.id)
    GroupEventReducer.reduce(
      event.event, id: event.id, into: &conversation,
      context: GroupReductionContext(
        localMember: myID, now: Date(),
        showsReadReceipts: showsReadReceipts(.group(event.groupID))))
    candidate[event.groupID] = conversation
    guard isNew, case .message(let message) = event.event, message.sender != myID else {
      return nil
    }
    return message.id
  }
}

extension SessionManager.GroupHistoryEvent {
  var isDeletion: Bool {
    if case .deleted = event { return true }
    return false
  }
}
