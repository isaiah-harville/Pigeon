import Foundation
import PigeonClientSDK

nonisolated extension FakeEngine {
  private func sendToGroup(_ groupID: String, _ body: (MemberRef) -> EventBody) throws {
    try edit { state in
      guard let group = state.groups.first(where: { $0.groupId == groupID }), !group.dissolved
      else { throw refused("no such group") }
      let sender = MemberRef(memberId: state.memberID, personId: nil, isMe: false)
      let sent = body(sender)
      switch sent {
      case .groupMessage, .groupReaction: state.history.awaitEcho(sent)
      default: state.history.record(sent, me: state.memberID, chat: nil)
      }
      for member in group.members where member != state.memberID {
        state.send(.groupEvent(sent), to: member)
      }
    }
  }

  private func change(_ groupID: String, _ apply: (inout Group) -> Void, _ change: GroupChange)
    throws
  {
    try edit { state in
      guard let index = state.groups.firstIndex(where: { $0.groupId == groupID }) else {
        throw refused("no such group")
      }
      let before = state.groups[index].members
      apply(&state.groups[index])
      let group = state.groups[index]
      let event = EventBody.groupChanged(
        groupId: groupID, by: state.memberID, personId: nil, change: change)
      state.emit(event)
      for member in Set(before + group.members) where member != state.memberID {
        state.send(.group(group), to: member)
        state.send(.groupEvent(event), to: member)
      }
    }
  }

  func createGroup(name: String, memberIds: [String], relayUrl: String) async throws {
    try edit { state in
      for member in memberIds where state.contacts[member] == nil {
        throw MessagingError.Unknown(message: "no such contact")
      }
      let group = Group(
        groupId: (UUID().uuidString + UUID().uuidString).replacingOccurrences(of: "-", with: "")
          .lowercased(),
        name: name, relayUrl: relayUrl, owner: state.memberID, admins: [state.memberID],
        members: [state.memberID] + memberIds, pendingInvitees: [], dissolved: false,
        leaving: false, changePending: false, epoch: 1, revision: 1)
      state.groups.append(group)
      state.emit(.groupCreated(groupId: group.groupId, name: name, owner: group.owner))
      for member in memberIds { state.send(.group(group), to: member) }
    }
  }

  func sendGroupText(groupId: String, text: String, id: String?) throws -> String {
    try sendGroupMessage(
      groupId: groupId, text: text, attachments: [], linkPreview: nil, replyTo: nil, id: id)
  }

  func sendGroupMessage(
    groupId: String, text: String, attachments: [Attachment], linkPreview: LinkPreview?,
    replyTo: String?, id: String?
  ) throws -> String {
    let command = id ?? UUID().uuidString.lowercased()
    let messageID = String(command.replacingOccurrences(of: "-", with: "").reversed())
    guard try edit({ $0.sentIDs.insert(command).inserted }) else { return messageID }
    try sendToGroup(groupId) { from in
      .groupMessage(
        groupId: groupId, from: from, messageId: messageID, text: text, replyTo: replyTo,
        linkPreview: linkPreview, attachments: attachments)
    }
    return messageID
  }

  func editGroupText(groupId: String, messageId: String, text: String, id: String?) throws {
    try sendToGroup(groupId) { from in
      .groupMessageEdited(
        groupId: groupId, from: from, editId: id ?? "", messageId: messageId, text: text)
    }
  }

  func deleteGroupMessageForEveryone(groupId: String, messageId: String) throws {
    try sendToGroup(groupId) { from in
      .groupMessageDeleted(groupId: groupId, from: from, deletionId: "", messageId: messageId)
    }
  }

  func markGroupRead(groupId: String, messages: [GroupReadMessage]) throws {
    try sendToGroup(groupId) { from in
      .groupRead(groupId: groupId, by: from, messageIds: messages.map(\.messageId))
    }
  }

  func setGroupTyping(groupId: String, typing: Bool) throws {
    try sendToGroup(groupId) { .groupTyping(groupId: groupId, from: $0, typing: typing) }
  }

  func sendGroupReaction(groupId: String, messageId: String, reaction: String?) throws {
    try sendToGroup(groupId) { from in
      .groupReaction(groupId: groupId, from: from, messageId: messageId, reaction: reaction)
    }
  }

  func addGroupMember(groupId: String, memberId: String) throws {
    guard try contacts().contains(where: { $0.memberId == memberId }) else {
      throw MessagingError.Unknown(message: "no such contact")
    }
    try change(groupId, { $0.members.append(memberId) }, .memberAdded(member: memberId))
  }

  func removeGroupMember(groupId: String, memberId: String) throws {
    try change(
      groupId, { $0.members.removeAll { $0 == memberId } }, .memberRemoved(member: memberId))
  }

  func leaveGroup(groupId: String) throws {
    let me = state.memberID
    try change(groupId, { $0.members.removeAll { $0 == me } }, .memberLeft(member: me))
  }

  func promoteGroupAdmin(groupId: String, memberId: String) throws {
    try change(groupId, { $0.admins.append(memberId) }, .adminPromoted(member: memberId))
  }

  func demoteGroupAdmin(groupId: String, memberId: String) throws {
    try change(
      groupId, { $0.admins.removeAll { $0 == memberId } }, .adminDemoted(member: memberId))
  }

  func dissolveGroup(groupId: String) throws {
    try change(groupId, { $0.dissolved = true }, .dissolved)
  }

  func renameGroup(groupId: String, name: String) throws {
    try change(groupId, { $0.name = name }, .renamed(name: name))
  }

  func moveGroup(groupId: String, relayUrl: String) async throws {
    try change(groupId, { $0.relayUrl = relayUrl }, .relayChanged(relayUrl: relayUrl))
  }

  func recoverGroup(groupId: String, relayUrl: String) async throws {
    try await moveGroup(groupId: groupId, relayUrl: relayUrl)
  }

  func group(groupId: String) throws -> Group {
    guard let group = try groups().first(where: { $0.groupId == groupId }) else {
      throw refused("no such group")
    }
    return group
  }

  func groups() throws -> [Group] { read(\.groups) }
  func invites() throws -> [Invite] { read(\.invites) }
  func joins() throws -> [InviteJoin] { read(\.joins) }
  func createInvite(groupId _: String, mode _: InviteMode, expiresAtMs _: Int64) throws -> Invite {
    throw refused("not in tests")
  }
  func revokeInvite(link: String) throws { try edit { $0.invites.removeAll { $0.link == link } } }
  func decideRequest(link _: String, requestId _: String, approve _: Bool) throws {}
  func join(link: String) throws -> InviteJoin {
    try edit { state in
      let join = InviteJoin(link: link, groupId: "", progress: .pending)
      state.joins.append(join)
      return join
    }
  }
}
