import Foundation
import PigeonClientSDK

extension SessionManager {
  enum GroupInviteError: Error {
    case invalidTicket
  }

  @discardableResult
  func createGroupInvite(
    groupID: Data, publicMode: Bool, expiresAt: Date
  ) throws -> GroupInviteLink {
    let invite = try requireEngine().createInvite(
      groupId: groupID.hexEncoded, mode: publicMode ? .public : .private,
      expiresAtMs: expiresAt.unixMilliseconds)
    absorbEngineEvents()
    guard let link = GroupInviteLink(scanned: invite.link) else {
      throw GroupInviteError.invalidTicket
    }
    return link
  }

  /// The links that this device made. The user's other devices have their own.
  func inviteLinks(to group: ChatGroup) -> [GroupInviteLink] {
    groupInvites.filter { $0.groupId == group.groupID.hexEncoded }
      .compactMap { GroupInviteLink(scanned: $0.link) }
  }

  func revokeGroupInvite(_ link: GroupInviteLink) throws {
    try requireEngine().revokeInvite(link: address(link))
    absorbEngineEvents()
  }

  func requestGroupInviteJoin(_ link: GroupInviteLink) throws {
    _ = try requireEngine().join(link: address(link))
    absorbEngineEvents()
  }

  func decideGroupInviteRequest(_ request: JoinRequest, of invite: Invite, approve: Bool) throws {
    try requireEngine().decideRequest(
      link: invite.link, requestId: request.requestId, approve: approve)
    absorbEngineEvents()
  }

  private func address(_ link: GroupInviteLink) throws -> String {
    guard let url = link.shareURL else { throw GroupInviteError.invalidTicket }
    return url.absoluteString
  }
}
