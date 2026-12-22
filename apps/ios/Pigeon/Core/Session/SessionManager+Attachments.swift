import Foundation
import PigeonClientSDK
import PigeonFFI

/// Where an attachment's message lives in history.
enum AttachmentLocation: Hashable {
  case direct(contactID: Data, messageID: UUID)
  case group(groupID: Data, entryID: String)
}

enum AttachmentSendError: LocalizedError, Equatable {
  case unavailable
  case tooMany
  case tooLarge
  case saveFailed

  var errorDescription: String? {
    switch self {
    case .unavailable: "Attachments aren't available right now."
    case .tooMany: "You can send up to 10 attachments in one message."
    case .tooLarge: MediaPreparationError.tooLarge.errorDescription
    case .saveFailed: "Pigeon couldn't save this attachment on your phone. Try again."
    }
  }
}

extension SessionManager {
  /// Sends text with attachments in a 1:1 chat. The media is sealed into the
  /// media store first, so the message shows at once; it goes to the contact
  /// only after every chunk is stored on one of their relays.
  func send(
    _ text: String, attachments prepared: [PreparedAttachment], includingLocation: Bool,
    replySnippet: String?, to contact: Contact
  ) throws {
    guard canSendMessage(to: contact),
      let contactIndex = contacts.firstIndex(where: { $0.id == contact.id })
    else { throw AttachmentSendError.unavailable }
    let attachments = try sealOutgoing(prepared, includingLocation: includingLocation)
    if contacts[contactIndex].requestState == .outgoing {
      contacts[contactIndex].introductionSent = true
    }
    var message = ChatMessage(mine: true, text: text, pending: true)
    message.replySnippet = replySnippet
    message.transport = outboundChannel(for: contact)
    message.attachments = attachments
    guard record(message, for: contact.id) else {
      for attachment in attachments { mediaStore?.remove(attachment.id) }
      throw AttachmentSendError.saveFailed
    }
    uploadDirectAttachments(messageID: message.id, contactID: contact.id)
  }

  /// Seals each prepared attachment into the media store under a local id and
  /// deletes its plaintext. On any failure nothing is kept.
  func sealOutgoing(
    _ prepared: [PreparedAttachment], includingLocation: Bool
  ) throws -> [MessageAttachment] {
    defer { for item in prepared { item.discard() } }
    guard let store = mediaStore, isUnlocked else { throw AttachmentSendError.unavailable }
    guard !prepared.isEmpty, prepared.count <= Int(attachmentLimits().maxAttachmentsPerMessage)
    else { throw AttachmentSendError.tooMany }
    var sealed: [MessageAttachment] = []
    for item in prepared {
      let variant = item.variant(includingLocation: includingLocation)
      guard variant.size <= MediaPreparer.maximumBytes else {
        for attachment in sealed { store.remove(attachment.id) }
        throw AttachmentSendError.tooLarge
      }
      let id = MessageAttachment.localID()
      do {
        try store.save(id, from: variant.url)
      } catch {
        for attachment in sealed { store.remove(attachment.id) }
        throw AttachmentSendError.saveFailed
      }
      sealed.append(
        MessageAttachment(
          id: id, mediaType: variant.mediaType, fileName: item.fileName, size: variant.size,
          width: variant.width, height: variant.height,
          durationMilliseconds: item.durationMilliseconds, thumbnail: item.thumbnail,
          pointer: nil, state: .uploading))
    }
    return sealed
  }

  func uploadDirectAttachments(messageID: UUID, contactID: Data) {
    guard let contact = contacts.first(where: { $0.id == contactID }),
      let message = conversationStore.message(id: messageID, for: contactID)
    else { return }
    let scope = AttachmentUploadScope.mailbox(
      recipient: contact.mailboxAddress, relays: contact.relayURLs.map(\.absoluteString))
    attachmentTransfers.start(messageID.uuidString) { [weak self] in
      guard let self else { return }
      do {
        let uploaded = try await self.uploadAttachments(message.attachments, scope: scope)
        self.finishDirectUpload(uploaded, messageID: messageID, contactID: contactID)
      } catch {
        self.failDirectUpload(messageID: messageID, contactID: contactID)
      }
    }
  }

  private func failDirectUpload(messageID: UUID, contactID: Data) {
    conversationStore.editAttachments(messageID: messageID, contactID: contactID) { list in
      for index in list.indices where list[index].pointer == nil {
        list[index].state = .uploadFailed
      }
    }
    setDelivery(.failed, messageID: messageID, contactID: contactID)
    persist()
  }

  private func finishDirectUpload(
    _ uploaded: [MessageAttachment], messageID: UUID, contactID: Data
  ) {
    guard let contact = contacts.first(where: { $0.id == contactID }) else { return }
    conversationStore.editAttachments(messageID: messageID, contactID: contactID) { list in
      list = uploaded
    }
    guard persist(), let message = conversationStore.message(id: messageID, for: contactID)
    else { return }
    transmit(message, to: contact)
    armDeliveryDeadline(messageID: messageID, contactID: contactID)
  }

  /// Uploads every attachment and returns them with their pointers, the
  /// thumbnails shrunk until the pointers fit one message. Throws when any
  /// upload fails.
  func uploadAttachments(
    _ attachments: [MessageAttachment], scope: AttachmentUploadScope
  ) async throws -> [MessageAttachment] {
    guard let store = mediaStore, connectivityEnabled else {
      throw AttachmentTransferError.uploadFailed
    }
    defer { attachmentTransfers.clearProgress(attachments.map(\.id)) }
    var uploads: [UploadedAttachment] = []
    for attachment in attachments {
      let transfer = AttachmentTransfer(
        store: store, session: attachmentTransfers.session,
        progress: attachmentTransfers.reporter(for: attachment.id))
      uploads.append(try await transfer.upload(id: attachment.id, scope: scope))
    }
    return try Self.pointed(attachments, uploads: uploads)
  }

  private static func pointed(
    _ attachments: [MessageAttachment], uploads: [UploadedAttachment]
  ) throws -> [MessageAttachment] {
    func description(_ attachment: MessageAttachment, thumbnail: Data) -> AttachmentDescription {
      AttachmentDescription(
        mediaType: attachment.mediaType, fileName: attachment.fileName, width: attachment.width,
        height: attachment.height, durationMs: attachment.durationMilliseconds,
        thumbnail: thumbnail)
    }
    let baseBytes = try zip(attachments, uploads).map { attachment, upload in
      try upload.sealer.pointer(
        relayUrl: upload.relayURL, description: description(attachment, thumbnail: Data())
      ).count
    }
    let thumbnails = ThumbnailBudget.fit(
      thumbnails: attachments.map(\.thumbnail), baseBytes: baseBytes,
      limit: ThumbnailBudget.maximumPointersBytes, shrink: BoundedImage.shrinkThumbnail)
    return try zip(attachments, zip(uploads, thumbnails)).map { attachment, pair in
      var pointed = attachment
      pointed.thumbnail = pair.1
      pointed.pointer = try pair.0.sealer.pointer(
        relayUrl: pair.0.relayURL, description: description(attachment, thumbnail: pair.1))
      pointed.state = .stored
      return pointed
    }
  }

  /// Uploads a failed message's attachments again.
  func retryAttachmentUpload(messageID: UUID, contact: Contact) {
    guard isUnlocked else { return }
    conversationStore.editAttachments(messageID: messageID, contactID: contact.id) { list in
      for index in list.indices where list[index].state == .uploadFailed {
        list[index].state = .uploading
      }
    }
    setDelivery(.sending, messageID: messageID, contactID: contact.id)
    persist()
    uploadDirectAttachments(messageID: messageID, contactID: contact.id)
  }

  /// Fetches an attachment's blobs, verifies, and seals them. Runs only after
  /// unlock, from a view; a cold launch while locked never fetches.
  func fetchAttachment(_ attachment: MessageAttachment, at location: AttachmentLocation) {
    guard isUnlocked, let store = mediaStore, let encoded = attachment.pointer,
      !attachmentTransfers.isActive(attachment.id)
    else { return }
    switch attachment.state {
    case .remote, .fetchFailed, .saveFailed: break
    case .uploading, .uploadFailed, .stored, .missing: return
    }
    if store.contains(attachment.id) {
      setAttachmentState(.stored, id: attachment.id, at: location)
      return
    }
    guard connectivityEnabled else {
      setAttachmentState(.fetchFailed, id: attachment.id, at: location)
      return
    }
    guard let pointer = try? PigeonAttachmentPointer(encoded: encoded) else { return }
    guard holdsAttachments(relayURL: pointer.relayURL, at: location) else {
      setAttachmentState(.missing, id: attachment.id, at: location)
      return
    }
    let transfer = AttachmentTransfer(
      store: store, session: attachmentTransfers.session,
      progress: attachmentTransfers.reporter(for: attachment.id))
    attachmentTransfers.start(attachment.id) { [weak self] in
      let state: MessageAttachment.State
      do {
        try await transfer.download(pointer: pointer, id: attachment.id)
        state = .stored
      } catch AttachmentTransferError.missing {
        state = .missing
      } catch AttachmentTransferError.saveFailed {
        state = .saveFailed
      } catch {
        state = .fetchFailed
      }
      self?.attachmentTransfers.clearProgress([attachment.id])
      self?.setAttachmentState(state, id: attachment.id, at: location)
    }
  }

  func setAttachmentState(
    _ state: MessageAttachment.State, id: String, at location: AttachmentLocation
  ) {
    editAttachments(at: location) { list in
      for index in list.indices where list[index].id == id { list[index].state = state }
    }
    persist()
  }

  func editAttachments(
    at location: AttachmentLocation, _ edit: (inout [MessageAttachment]) -> Void
  ) {
    switch location {
    case .direct(let contactID, let messageID):
      conversationStore.editAttachments(messageID: messageID, contactID: contactID, edit)
    case .group(let groupID, let entryID):
      guard
        let index = groupConversations[groupID]?.messages.firstIndex(where: { entry in
          entry.id == entryID
        })
      else { return }
      var list = groupConversations[groupID]?.messages[index].attachments ?? []
      edit(&list)
      groupConversations[groupID]?.messages[index].attachments = list
    }
  }

  /// A relaunch ends every upload in flight; those messages show failed with
  /// Retry.
  func failInterruptedUploads() {
    for contactID in conversationStore.conversations.keys {
      for message in conversationStore.messages(for: contactID)
      where message.attachments.contains(where: { $0.state == .uploading }) {
        conversationStore.editAttachments(messageID: message.id, contactID: contactID) { list in
          for index in list.indices where list[index].state == .uploading {
            list[index].state = .uploadFailed
          }
        }
        setDelivery(.failed, messageID: message.id, contactID: contactID)
      }
    }
    failInterruptedGroupUploads()
  }

  /// Deletes stored media that no message names any more.
  func pruneMedia() {
    var keep = conversationStore.attachmentIDs
    for conversation in groupConversations.values {
      for entry in conversation.messages { keep.formUnion(entry.attachments.map(\.id)) }
    }
    mediaStore?.removeAll(except: keep)
  }

  /// A group message deleted for everyone leaves media no message names.
  func pruneMedia(afterDeletionsIn events: [PigeonCoreEvent]) {
    let deletes = events.contains { event in
      if case .groupMessageDeleted = event.body { return true }
      return false
    }
    if deletes { pruneMedia() }
  }
}
