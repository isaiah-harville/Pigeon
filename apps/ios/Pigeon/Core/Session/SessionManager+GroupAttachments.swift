import Foundation

extension SessionManager {
  /// Sends text with attachments to a group. Until every chunk is on the
  /// group relay it waits as a local entry; then it goes out like any group
  /// message.
  func sendGroupMessage(
    _ text: String, attachments prepared: [PreparedAttachment], includingLocation: Bool,
    in group: ChatGroup, replyToMessageID: String?
  ) throws {
    guard group.isActive(for: myID) else {
      for item in prepared { item.discard() }
      throw GroupMessagingError.inactiveGroup
    }
    let attachments = try sealOutgoing(prepared, includingLocation: includingLocation)
    let entry: GroupChatEntry
    do {
      entry = try recordOutgoing(
        text, in: group.groupID, replyToMessageID: replyToMessageID, linkPreview: nil,
        attachments: attachments)
    } catch {
      for attachment in attachments { mediaStore?.remove(attachment.id) }
      throw AttachmentSendError.saveFailed(cause: error)
    }
    uploadGroupAttachments(entryID: entry.id, groupID: group.groupID)
  }

  func uploadGroupAttachments(entryID: String, groupID: Data) {
    guard let group = groups.first(where: { $0.groupID == groupID }),
      let entry = groupConversations[groupID]?.messages.first(where: { $0.id == entryID })
    else {
      failGroupUpload(entryID: entryID, groupID: groupID)
      return
    }
    attachmentTransfers.start(entryID) { [weak self] in
      guard let self else { return }
      do {
        let uploaded = try await self.uploadAttachments(
          entry.attachments, to: .group(groupID.hexEncoded), relays: [group.relayURL])
        try self.finishGroupUpload(uploaded, entryID: entryID, groupID: groupID)
      } catch {
        self.failGroupUpload(entryID: entryID, groupID: groupID)
      }
    }
  }

  /// The attachments keep their local ids, so this device never fetches its
  /// own upload.
  private func finishGroupUpload(
    _ uploaded: [MessageAttachment], entryID: String, groupID: Data
  ) throws {
    editAttachments(at: .group(groupID: groupID, entryID: entryID)) { $0 = uploaded }
    guard persist() else { throw AttachmentSendError.saveFailed() }
    try handGroupEntry(entryID, in: groupID)
  }

  func failGroupUpload(entryID: String, groupID: Data) {
    guard
      let index = groupConversations[groupID]?.messages.firstIndex(where: { entry in
        entry.id == entryID
      })
    else { return }
    markGroupEntryFailed(groupID: groupID, index: index)
    persist()
  }

  private func markGroupEntryFailed(groupID: Data, index: Int) {
    groupConversations[groupID]?.messages[index].delivery = GroupDeliverySummary(
      state: .failed, deliveredCount: 0, intendedCount: 0)
    var list = groupConversations[groupID]?.messages[index].attachments ?? []
    for item in list.indices where list[item].pointer == nil || list[item].state == .uploading {
      list[item].state = .uploadFailed
    }
    groupConversations[groupID]?.messages[index].attachments = list
  }

  func retryGroupAttachmentUpload(entryID: String, groupID: Data) {
    guard isUnlocked,
      let index = groupConversations[groupID]?.messages.firstIndex(where: { $0.id == entryID })
    else { return }
    groupConversations[groupID]?.messages[index].delivery = GroupDeliverySummary(
      state: .sending, deliveredCount: 0, intendedCount: 0)
    var list = groupConversations[groupID]?.messages[index].attachments ?? []
    for item in list.indices where list[item].pointer == nil { list[item].state = .uploading }
    groupConversations[groupID]?.messages[index].attachments = list
    persist()
    uploadGroupAttachments(entryID: entryID, groupID: groupID)
  }

  /// An entry whose attachments are all on the relay only has to be sent.
  func failInterruptedGroupUploads() {
    for (groupID, conversation) in groupConversations {
      for (index, entry) in conversation.messages.enumerated()
      where entry.id.hasPrefix(Self.localGroupEntryPrefix) && entry.delivery?.state == .sending
        && entry.attachments.contains(where: { $0.pointer == nil })
      {
        markGroupEntryFailed(groupID: groupID, index: index)
      }
    }
  }
}
