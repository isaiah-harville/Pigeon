import CoreGraphics
import Foundation
import UniformTypeIdentifiers

extension SessionManager {
  static let viewingDirectory = FileManager.default.temporaryDirectory
    .appendingPathComponent("Viewing", isDirectory: true)

  /// A plaintext copy of a stored attachment for Quick Look, a player, or a
  /// share sheet, under a sanitized name in its own temporary directory. The
  /// viewer deletes it when it closes; launch clears any left behind.
  func viewingCopy(of attachment: MessageAttachment) async throws -> URL {
    guard let store = mediaStore, isUnlocked else { throw MediaStoreError.notFound }
    let directory = Self.viewingDirectory.appendingPathComponent(UUID().uuidString)
    let url = directory.appendingPathComponent(Self.viewingName(attachment))
    try await Task.detached(priority: .userInitiated) {
      try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
      try store.export(attachment.id, to: url)
    }.value
    return url
  }

  func discardViewingCopy(_ url: URL) {
    guard url.path.hasPrefix(Self.viewingDirectory.path) else { return }
    try? FileManager.default.removeItem(at: url.deletingLastPathComponent())
  }

  static func clearViewingCopies() {
    for directory in [viewingDirectory] + MediaPreparer.temporaryDirectories {
      try? FileManager.default.removeItem(at: directory)
    }
  }

  /// A stored photo decoded through the full-image cap, scaled to at most
  /// `maxPixelSize` on its long edge; `nil` when it is over the cap or
  /// malformed, and then it is shown as a file.
  func displayImage(of attachment: MessageAttachment, maxPixelSize: Int) async -> CGImage? {
    guard let store = mediaStore, isUnlocked, attachment.size <= MediaPreparer.maximumBytes
    else { return nil }
    return await Task.detached(priority: .userInitiated) {
      guard let data = try? store.data(attachment.id) else { return nil }
      return BoundedImage.decode(data, limit: .full, maxPixelSize: maxPixelSize)
    }.value
  }

  /// The attachment as history holds it now, so a viewer opened on an older
  /// copy follows its transfer.
  func currentAttachment(
    _ attachment: MessageAttachment, at location: AttachmentLocation
  ) -> MessageAttachment {
    let list: [MessageAttachment]
    switch location {
    case .direct(let contactID, let messageID):
      list = conversationStore.message(id: messageID, for: contactID)?.attachments ?? []
    case .group(let groupID, let entryID):
      list =
        groupConversations[groupID]?.messages.first { $0.id == entryID }?.attachments ?? []
    }
    return list.first { $0.id == attachment.id } ?? attachment
  }

  func chatPhotos(with contact: Contact) -> [ChatPhoto] {
    ChatPhotos.direct(messages(with: contact), contactID: contact.id)
  }

  func senderName(of photo: ChatPhoto) -> String {
    if photo.mine { return "You" }
    switch photo.location {
    case .direct(let contactID, _):
      return contacts.first { $0.id == contactID }?.displayName ?? "Pigeon"
    case .group:
      return photo.senderIdentity.map(groupMemberName) ?? "Pigeon"
    }
  }

  static func viewingName(_ attachment: MessageAttachment) -> String {
    if let name = attachment.fileName {
      return MediaPreparer.sanitizedFileName(name)
    }
    let base: String
    switch attachment.kind {
    case .photo: base = "Photo"
    case .video: base = "Video"
    case .file: base = "Attachment"
    }
    guard let ext = UTType(mimeType: attachment.mediaType)?.preferredFilenameExtension else {
      return base
    }
    return "\(base).\(ext)"
  }
}
