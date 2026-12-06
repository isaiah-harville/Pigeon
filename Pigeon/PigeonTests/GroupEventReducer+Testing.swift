import Foundation
import PigeonFFI

@testable import Pigeon

extension GroupEventReducer {
  /// Reduces at the current time in a chat that shows read receipts.
  static func reduce(
    _ event: PigeonCoreEvent, into conversation: inout GroupConversation, localIdentity: Data
  ) throws {
    try reduce(
      event, into: &conversation,
      context: GroupReductionContext(
        localIdentity: localIdentity, now: Date(), showsReadReceipts: true))
  }
}
