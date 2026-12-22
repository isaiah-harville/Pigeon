import Foundation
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
    let groupEvents = events.compactMap(GroupHistoryEvent.init)
    for event in groupEvents {
      guard case .message(let message) = event.event, message.sender != myID else { continue }
      scheduleGroupAcknowledgementFlush(for: event.groupID)
    }
    try record(groupEvents)
    for event in events {
      guard case .directApplicationReceived(let direct) = event.body else { continue }
      try absorbDirectCoreEvent(direct)
    }
    return try acknowledgeCoreEvents(events.map(\.id))
  }
}
