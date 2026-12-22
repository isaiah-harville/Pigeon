import Foundation

extension PigeonGroupSecurityWarningEvent {
  init(proto: Pigeon_Wire_V1_GroupSecurityWarning) {
    self.init(
      groupID: proto.groupID, code: proto.code,
      evidenceID: proto.evidenceID, epoch: proto.epoch)
  }
}

extension PigeonGroupInviteeNotAddedEvent {
  init(proto: Pigeon_Wire_V1_GroupInviteeNotAdded) {
    self.init(
      groupID: proto.groupID, inviteeIdentity: proto.inviteeIdentity,
      reason: proto.reason, epoch: proto.epoch)
  }
}
