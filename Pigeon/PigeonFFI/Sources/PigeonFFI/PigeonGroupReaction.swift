import Foundation

/// Sets this member's reaction to a group message, or removes it when
/// `reaction` is nil.
public struct PigeonSendGroupReaction: Equatable, Sendable {
  public let groupID: Data
  public let targetMessageID: String
  public let reaction: String?
  public let senderTimestampMilliseconds: Int64

  public init(
    groupID: Data, targetMessageID: String, reaction: String?,
    senderTimestampMilliseconds: Int64
  ) {
    self.groupID = groupID
    self.targetMessageID = targetMessageID
    self.reaction = reaction
    self.senderTimestampMilliseconds = senderTimestampMilliseconds
  }
}

extension PigeonSendGroupReaction {
  func proto() -> Pigeon_Wire_V1_SendGroupReaction {
    var body = Pigeon_Wire_V1_SendGroupReaction()
    body.groupID = groupID
    body.targetMessageID = targetMessageID
    body.reaction = reaction ?? ""
    body.senderTimestampMs = senderTimestampMilliseconds
    return body
  }
}
