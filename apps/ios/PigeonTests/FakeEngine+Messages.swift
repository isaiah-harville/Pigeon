import Foundation
import PigeonClientSDK

@testable import Pigeon

nonisolated extension FakeEngine {
  func sendText(memberId: String, text: String, id: String?) throws -> String {
    try sendMessage(
      memberId: memberId, text: text, attachments: [], linkPreview: nil, replyQuote: nil, id: id)
  }

  func sendMessage(
    memberId: String, text: String, attachments: [Attachment], linkPreview: LinkPreview?,
    replyQuote: String?, id: String?
  ) throws -> String {
    let id = id ?? UUID().uuidString
    return try edit { state in
      let devices = state.devices(of: memberId)
      guard let contact = devices.lazy.compactMap({ state.contacts[$0] }).first,
        contact.relationship != .incomingRequest
      else {
        throw refused("not a contact")
      }
      guard state.sentIDs.insert(id.lowercased()).inserted else { return id }
      let isRequest = contact.relationship == .outgoingRequest
      if isRequest {
        guard !contact.introductionSent, attachments.isEmpty else {
          throw refused("one introduction, without attachments")
        }
        for device in devices { state.contacts[device]?.introductionSent = true }
      }
      let body = EventBody.message(
        from: state.reference, messageId: id, text: text, request: isRequest,
        sentAtMs: Date().unixMilliseconds, replyQuote: replyQuote, linkPreview: linkPreview,
        attachments: attachments)
      state.history.record(body, me: state.memberID, chat: memberId)
      for device in devices { state.send(.application(body), to: device, messageID: id) }
      return id
    }
  }

  func resend(
    memberId: String, messageId: String, sentAtMs: Int64, text: String,
    attachments: [Attachment], linkPreview: LinkPreview?, replyQuote: String?
  ) throws {
    try edit { state in
      guard !(state.waiting[memberId] ?? []).contains(where: { $0.messageID == messageId }) else {
        return
      }
      state.send(
        .application(.message(
          from: state.reference, messageId: messageId, text: text, request: false,
          sentAtMs: sentAtMs, replyQuote: replyQuote, linkPreview: linkPreview,
          attachments: attachments)),
        to: memberId, messageID: messageId)
    }
  }

  @discardableResult
  func apply(
    to member: String, id: String? = nil, _ body: (ContactRef) -> EventBody
  ) throws -> String {
    try edit { state in
      let devices = state.devices(of: member)
      guard devices.contains(where: { state.contacts[$0]?.relationship == .contact }) else {
        throw refused("not a contact")
      }
      state.history.record(body(state.reference), me: state.memberID, chat: member)
      for device in devices {
        state.send(.application(body(state.reference)), to: device, messageID: id)
      }
      return id ?? UUID().uuidString
    }
  }

  func sendReaction(memberId: String, messageId: String, reaction: String?) throws -> String {
    try apply(to: memberId) { .reaction(from: $0, messageId: messageId, reaction: reaction) }
  }

  func sendScreenshotNotice(memberId: String, id: String?) throws -> String {
    let id = id ?? UUID().uuidString
    return try apply(to: memberId, id: id) { .screenshotNotice(from: $0, messageId: id) }
  }

  func recommendRelays(memberId: String, relayUrls: [String], id: String?) throws -> String {
    let id = id ?? UUID().uuidString
    return try apply(to: memberId, id: id) { from in
      .relayRecommendation(from: from, messageId: id, relayUrls: relayUrls)
    }
  }

  func editText(memberId: String, messageId: String, text: String, id: String?) throws -> String {
    try apply(to: memberId) { from in
      .messageEdited(
        from: from, editId: id ?? UUID().uuidString, messageId: messageId, text: text)
    }
  }

  func deleteForEveryone(memberId: String, messageId: String) throws -> String {
    try apply(to: memberId) { from in
      .messageDeleted(from: from, deletionId: UUID().uuidString, messageId: messageId)
    }
  }

  func markRead(memberId: String, messageIds: [String]) throws {
    try apply(to: memberId) { from in
      .read(by: from, receiptId: UUID().uuidString, messageIds: messageIds)
    }
  }

  func setTyping(memberId: String, typing: Bool) throws {
    try apply(to: memberId) { .typing(from: $0, typing: typing) }
  }

  func fetchAttachment(
    attachment _: Attachment, path: String, transfer _: PigeonClientSDK.AttachmentTransfer?
  ) async throws {
    guard let relayFile else { throw MessagingError.Relay(message: "no relay") }
    try relayFile.write(to: URL(fileURLWithPath: path))
  }

  func uploadAttachment(
    memberId _: String, path: String, metadata: AttachmentMetadata,
    transfer _: PigeonClientSDK.AttachmentTransfer?
  ) async throws -> Attachment { try stored(path, metadata) }

  func uploadGroupAttachment(
    groupId _: String, path: String, metadata: AttachmentMetadata,
    transfer _: PigeonClientSDK.AttachmentTransfer?
  ) async throws -> Attachment { try stored(path, metadata) }

  private func stored(_ path: String, _ metadata: AttachmentMetadata) throws -> Attachment {
    let bytes = try Data(contentsOf: URL(fileURLWithPath: path))
    return try edit { _ in
      Attachment(
        mediaType: metadata.mediaType, fileName: metadata.fileName, size: UInt64(bytes.count),
        width: metadata.width, height: metadata.height, durationMs: metadata.durationMs,
        thumbnail: metadata.thumbnail ?? Data(), pointer: Data("pointer".utf8) + bytes.prefix(8))
    }
  }
}
