import Foundation
import PigeonClientSDK

/// Where an attachment's message lives in history.
enum AttachmentLocation: Hashable {
  case direct(contactID: Data, messageID: UUID)
  case group(groupID: Data, entryID: String)
}

enum AttachmentSendError: LocalizedError {
  case unavailable
  case requestPending
  case tooMany
  case tooLarge
  case saveFailed(cause: (any Error)? = nil)

  var errorDescription: String? {
    switch self {
    case .unavailable: "Attachments aren't available right now."
    case .requestPending: "You can send attachments once they accept your message request."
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
    answering: ChatMessage?, to contact: Contact
  ) throws {
    guard canSendMessage(to: contact),
      let contactIndex = contactIndex(contact.id)
    else { throw AttachmentSendError.unavailable }
    guard contacts[contactIndex].requestState == .none else {
      for item in prepared { item.discard() }
      throw AttachmentSendError.requestPending
    }
    let attachments = try sealOutgoing(prepared, includingLocation: includingLocation)
    var message = ChatMessage(mine: true, text: text, pending: true)
    message.replySnippet = answering.flatMap { quote(of: $0, to: contact) }
    message.transport = outboundChannel(for: contact)
    message.attachments = attachments
    guard record(message, for: contact.id) else {
      for attachment in attachments { mediaStore?.remove(attachment.id) }
      throw AttachmentSendError.saveFailed()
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
        throw AttachmentSendError.saveFailed(cause: error)
      }
      sealed.append(MessageAttachment(
        id: id, mediaType: variant.mediaType, fileName: item.fileName, size: variant.size,
        width: variant.width, height: variant.height,
        durationMilliseconds: item.durationMilliseconds, thumbnail: item.thumbnail,
        pointer: nil, state: .uploading))
    }
    return sealed
  }

  func uploadDirectAttachments(messageID: UUID, contactID: Data) {
    guard let contact = knownContact(contactID),
      let message = conversationStore.message(id: messageID, for: contactID)
    else { return }
    let relays = contact.relayURLs.map(\.absoluteString)
    attachmentTransfers.start(messageID.uuidString) { [weak self] in
      guard let self else { return }
      do {
        let uploaded = try await self.uploadAttachments(
          message.attachments, to: .contact(contactID.hexEncoded), relays: relays)
        self.finishDirectUpload(uploaded, messageID: messageID, contactID: contactID)
      } catch {
        self.failDirectUpload(messageID: messageID, contactID: contactID)
      }
    }
  }

  private func failDirectUpload(messageID: UUID, contactID: Data) {
    let contactID = currentChatID(contactID)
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
    guard let contact = knownContact(contactID) else { return }
    let contactID = contact.id
    conversationStore.editAttachments(messageID: messageID, contactID: contactID) { list in
      list = uploaded
    }
    guard persist(), let message = conversationStore.message(id: messageID, for: contactID)
    else { return }
    transmit(message, to: contact)
    armDeliveryDeadline(messageID: messageID, contactID: contactID)
  }

  /// Stores every attachment on one of `relays` and returns them with their
  /// pointers. Throws when any upload fails.
  func uploadAttachments(
    _ attachments: [MessageAttachment], to destination: EngineTransfer.Destination,
    relays: [String]
  ) async throws -> [MessageAttachment] {
    guard let store = mediaStore, let engine, connectivityEnabled, !isIdentityMoveFrozen else {
      throw AttachmentSendError.unavailable
    }
    defer { attachmentTransfers.clearProgress(attachments.map(\.id)) }
    var uploaded: [MessageAttachment] = []
    for attachment in ThumbnailBudget.fitted(attachments, relays: relays) {
      guard attachment.pointer == nil else {
        uploaded.append(attachment)
        continue
      }
      let transfer = EngineTransfer(
        engine: engine, store: store,
        progress: attachmentTransfers.reporter(for: attachment.id))
      uploaded.append(try await transfer.upload(attachment, to: destination))
    }
    return uploaded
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
    guard isUnlocked, let store = mediaStore, attachment.pointer != nil,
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
    guard connectivityEnabled, let engine, !isIdentityMoveFrozen else {
      setAttachmentState(.fetchFailed, id: attachment.id, at: location)
      return
    }
    let transfer = EngineTransfer(
      engine: engine, store: store, progress: attachmentTransfers.reporter(for: attachment.id))
    let place = historyPlace(of: attachment, at: location)
    attachmentTransfers.start(attachment.id) { [weak self] in
      let fetched = await transfer.fetch(attachment, keptAs: place)
      self?.attachmentTransfers.clearProgress([attachment.id])
      if fetched.isInHistory { self?.markInHistory([attachment.id], at: location) }
      self?.setAttachmentState(fetched.state, id: attachment.id, at: location)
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
      conversationStore.editAttachments(
        messageID: messageID, contactID: currentChatID(contactID), edit)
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
}
