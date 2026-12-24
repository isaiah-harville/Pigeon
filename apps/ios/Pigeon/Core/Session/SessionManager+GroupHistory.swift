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
      if case .read(let ids, let member) = event.event, isMine(member) {
        try noteRead(ids, in: event.groupID)
        continue
      }
      if let entryID = try reduce(event, into: &candidate) {
        arrivals.append((event.groupID, entryID))
      }
    }
    if candidate != groupConversations {
      groupConversations = candidate
      guard persist() else { throw HistoryError.saveFailed }
      if events.contains(where: \.isDeletion) { pruneMedia() }
    }
    for arrival in arrivals { announceGroupMessage(arrival.entryID, in: arrival.groupID) }
    showTyping(events)
  }

  /// The user read these on another device.
  private func noteRead(_ messageIDs: [String], in groupID: Data) throws {
    let ids = Set(messageIDs)
    let entries = groupConversations[groupID]?.messages ?? []
    let read = entries.filter { !$0.mine && ids.contains($0.id) }
    noteReadElsewhere(.group(groupID), upTo: read.map(\.date).max())
    guard persist() else { throw HistoryError.saveFailed }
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
  ) throws -> String? {
    var conversation = candidate[event.groupID] ?? GroupConversation(id: event.groupID)
    let known = conversation.messages.count
    if let index = conversation.heldIndex(of: event.event) {
      conversation.messages[index] = try heldEntry(
        conversation.messages[index], in: event.groupID)
    } else {
      GroupEventReducer.reduce(
        event.event, id: event.id, into: &conversation,
        context: GroupReductionContext(
          localMember: myID, otherDevices: Set(ownDevices.map(\.id)), now: Date(),
          showsReadReceipts: showsReadReceipts(.group(event.groupID))))
    }
    guard case .message(let message) = event.event, conversation.messages.count > known else {
      candidate[event.groupID] = conversation
      return nil
    }
    let added = conversation.messages.count - 1
    conversation.messages[added] = try heldEntry(conversation.messages[added], in: event.groupID)
    candidate[event.groupID] = conversation
    return isMine(message.sender) ? nil : message.id
  }

  /// Applies a change of this user's that the engine took.
  func changeEntry(
    _ entryID: String, in groupID: Data, _ apply: (inout GroupConversation) -> Void
  ) throws {
    guard var conversation = groupConversations[groupID],
      let index = conversation.messages.firstIndex(where: { $0.id == entryID })
    else { return }
    if conversation.messages[index].isHeld {
      conversation.messages[index] = try heldEntry(conversation.messages[index], in: groupID)
    } else {
      apply(&conversation)
      conversation.messages[index].kept?.differs = true
    }
    groupConversations[groupID] = conversation
  }
}

extension GroupChatEntry {
  /// Whether history decides what this entry says.
  var isHeld: Bool { kept?.differs == false }
}

extension GroupConversation {
  /// The entry that `event` changes, when history has already changed it.
  func heldIndex(of event: GroupChatEvent) -> Int? {
    let changed: String
    switch event {
    case .reaction(let id, _, _), .edited(let id, _, _), .deleted(let id, _): changed = id
    default: return nil
    }
    return messages.firstIndex { $0.id == changed && $0.isHeld }
  }
}

extension SessionManager.GroupHistoryEvent {
  var isDeletion: Bool {
    if case .deleted = event { return true }
    return false
  }
}
