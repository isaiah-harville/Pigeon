import Foundation
import PigeonClientSDK
import PigeonFFI

extension SessionManager {
  /// Saves the reduced app history before removing the events from the core
  /// checkpoint, so a failed save leaves the events to replay.
  ///
  /// Until its events are removed, every core command absorbs them again and
  /// fails the same way. So this throws only for a failure of this device,
  /// which a retry can outlast. Whatever another person sends is consumed.
  @discardableResult
  func absorbCoreEvents(_ events: [PigeonCoreEvent]) throws -> PigeonCoreSnapshot? {
    guard !events.isEmpty else { return nil }
    var candidate = groupConversations
    var directEvents: [PigeonDirectApplicationReceivedEvent] = []
    var arrivals: [(groupID: Data, entryID: String)] = []
    var typing: [PigeonGroupTypingChangedEvent] = []
    for event in events {
      switch event.body {
      case .directApplicationReceived(let direct):
        directEvents.append(direct)
        continue
      case .groupTypingChanged(let value):
        typing.append(value)
        continue
      default:
        break
      }
      if let arrival = reduceGroupEvent(event, into: &candidate) { arrivals.append(arrival) }
    }
    if candidate != groupConversations {
      groupConversations = candidate
      guard persist() else { throw PlatformError.Unavailable }
      pruneMedia(afterDeletionsIn: events)
    }
    for arrival in arrivals { announceGroupMessage(arrival.entryID, in: arrival.groupID) }
    for value in typing {
      receiveTyping(value.typing, from: value.senderIdentity, in: .group(value.groupID))
    }
    for event in directEvents {
      try absorbDirectCoreEvent(event)
    }
    return try acknowledgeCoreEvents(events.map(\.id))
  }

  /// Returns the group and message id of a message from someone else that this
  /// event adds for the first time, so it can be announced after the save.
  private func reduceGroupEvent(
    _ event: PigeonCoreEvent, into candidate: inout [Data: GroupConversation]
  ) -> (groupID: Data, entryID: String)? {
    guard let groupID = event.groupID else { return nil }
    var incoming: String?
    if case .groupMessageReceived(let received) = event.body, received.senderIdentity != myID {
      incoming = received.messageID
      scheduleGroupAcknowledgementFlush(for: groupID)
    }
    var conversation = candidate[groupID] ?? GroupConversation(id: groupID)
    let isNew = !conversation.hasProcessed(event.id)
    GroupEventReducer.reduce(
      event, into: &conversation,
      context: GroupReductionContext(
        localIdentity: myID, now: Date(),
        showsReadReceipts: showsReadReceipts(.group(groupID))))
    candidate[groupID] = conversation
    guard isNew, let incoming else { return nil }
    return (groupID, incoming)
  }
}
