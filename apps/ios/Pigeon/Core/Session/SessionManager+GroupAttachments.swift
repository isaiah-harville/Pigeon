import Foundation
import PigeonClientSDK
import PigeonFFI

extension SessionManager {
  static let localGroupEntryPrefix = "local-"

  /// Sends text with attachments to a group. Until every chunk is on the
  /// group relay the message is a local entry; then it goes through the core
  /// like any group message and the local entry gives way to the core's.
  func sendGroupMessage(
    _ text: String, attachments prepared: [PreparedAttachment], includingLocation: Bool,
    in group: PigeonGroupState, replyToMessageID: String?
  ) throws {
    guard !group.dissolved, group.memberIdentities.contains(myID) else {
      for item in prepared { item.discard() }
      throw GroupMessagingError.inactiveGroup
    }
    let attachments = try sealOutgoing(prepared, includingLocation: includingLocation)
    var entry = GroupChatEntry(
      id: Self.localGroupEntryPrefix + UUID().uuidString.lowercased(),
      senderIdentity: myID, mine: true,
      content: .message(text, replyToMessageID: replyToMessageID), epoch: group.epoch)
    entry.delivery = GroupDeliverySummary(state: .sending, deliveredCount: 0, intendedCount: 0)
    entry.attachments = attachments
    groupConversations[group.groupID, default: GroupConversation(id: group.groupID)]
      .messages.append(entry)
    guard persist() else {
      for attachment in attachments { mediaStore?.remove(attachment.id) }
      throw AttachmentSendError.saveFailed
    }
    uploadGroupAttachments(entryID: entry.id, groupID: group.groupID)
  }

  func uploadGroupAttachments(entryID: String, groupID: Data) {
    guard let group = groups.first(where: { $0.groupID == groupID }),
      let entry = groupConversations[groupID]?.messages.first(where: { $0.id == entryID }),
      let relay = URL(string: group.relayURL),
      let relayURL = BlobRelayProtocol.pointerRelayURL(forGroupRelay: relay)
    else {
      failGroupUpload(entryID: entryID, groupID: groupID)
      return
    }
    let readers = UInt32(max(1, group.memberIdentities.count - 1))
    let authorize: BlobPutAuthorizer = { [weak self] locator in
      guard let client = self?.coreClient else { throw PlatformError.Unavailable }
      return try client.groupBlobPutAuthorization(
        groupID: groupID, locator: locator, readers: readers)
    }
    let scope = AttachmentUploadScope.group(
      relayURL: relayURL, readers: readers, authorize: authorize)
    attachmentTransfers.start(entryID) { [weak self] in
      guard let self else { return }
      do {
        let uploaded = try await self.uploadAttachments(entry.attachments, scope: scope)
        self.finishGroupUpload(uploaded, entryID: entryID, groupID: groupID)
      } catch {
        self.failGroupUpload(entryID: entryID, groupID: groupID)
      }
    }
  }

  private func finishGroupUpload(
    _ uploaded: [MessageAttachment], entryID: String, groupID: Data
  ) {
    guard let entry = groupConversations[groupID]?.messages.first(where: { $0.id == entryID }),
      case .message(let text, let replyTo) = entry.content,
      let group = groups.first(where: { $0.groupID == groupID }),
      let pointers = try? uploaded.pointers()
    else {
      failGroupUpload(entryID: entryID, groupID: groupID)
      return
    }
    let before = Set(groupConversations[groupID]?.messages.map(\.id) ?? [])
    do {
      try sendGroupMessage(
        text, in: group, replyToMessageID: replyTo, linkPreview: nil, attachments: pointers)
    } catch {
      failGroupUpload(entryID: entryID, groupID: groupID)
      return
    }
    var localIDs: [String: String] = [:]
    for (attachment, pointer) in zip(uploaded, pointers) {
      localIDs[MessageAttachment.id(of: pointer)] = attachment.id
    }
    adoptLocalMedia(localIDs, groupID: groupID, excluding: before)
    groupConversations[groupID]?.messages.removeAll { $0.id == entryID }
    persist()
  }

  /// Points the core's entry for a message we sent at the media we already
  /// hold, so it never fetches its own upload.
  private func adoptLocalMedia(
    _ localIDs: [String: String], groupID: Data, excluding before: Set<String>
  ) {
    guard var messages = groupConversations[groupID]?.messages else { return }
    for index in messages.indices where !before.contains(messages[index].id) {
      for item in messages[index].attachments.indices {
        guard let local = localIDs[messages[index].attachments[item].id] else { continue }
        messages[index].attachments[item].id = local
        messages[index].attachments[item].state = .stored
      }
    }
    groupConversations[groupID]?.messages = messages
  }

  private func failGroupUpload(entryID: String, groupID: Data) {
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
    for item in list.indices { list[item].state = .uploading }
    groupConversations[groupID]?.messages[index].attachments = list
    persist()
    uploadGroupAttachments(entryID: entryID, groupID: groupID)
  }

  func failInterruptedGroupUploads() {
    for (groupID, conversation) in groupConversations {
      for (index, entry) in conversation.messages.enumerated()
      where entry.id.hasPrefix(Self.localGroupEntryPrefix) && entry.delivery?.state == .sending {
        markGroupEntryFailed(groupID: groupID, index: index)
      }
    }
  }
}
