import PhotosUI
import SwiftUI
import UniformTypeIdentifiers

/// A photo, video, or file handed over by the photo picker, a drop, or a
/// paste, copied out of the system's temporary location.
struct PickedMedia: Transferable {
  enum Kind {
    case photo
    case video
    case file
  }

  let url: URL
  let kind: Kind

  static var transferRepresentation: some TransferRepresentation {
    FileRepresentation(importedContentType: .movie) { received in
      try PickedMedia(copying: received.file, kind: .video)
    }
    FileRepresentation(importedContentType: .image) { received in
      try PickedMedia(copying: received.file, kind: .photo)
    }
    FileRepresentation(importedContentType: .data) { received in
      try PickedMedia(copying: received.file, kind: .file)
    }
  }

  init(copying source: URL, kind: Kind) throws {
    let workspace = try MediaPreparer.makeWorkspace()
    let destination = workspace.appendingPathComponent(
      MediaPreparer.sanitizedFileName(source.lastPathComponent))
    try FileManager.default.copyItem(at: source, to: destination)
    self.url = destination
    self.kind = kind
  }

  nonisolated func prepare() async throws -> PreparedAttachment {
    defer { try? FileManager.default.removeItem(at: url.deletingLastPathComponent()) }
    switch kind {
    case .photo: return try MediaPreparer.preparePhoto(at: url)
    case .video: return try await MediaPreparer.prepareVideo(at: url)
    case .file: return try MediaPreparer.prepareFile(at: url)
    }
  }
}

/// What the composer will attach to the next message. Preparing (re-encoding
/// a photo, exporting a video) runs off the main actor.
@MainActor
@Observable
final class ComposerAttachments {
  static let limit = 10

  private(set) var items: [PreparedAttachment] = []
  private(set) var preparing = 0
  var includeLocation = false
  var error: String?

  var isEmpty: Bool { items.isEmpty }
  var isBusy: Bool { preparing > 0 }
  var hasPhotos: Bool { items.contains { $0.kind == .photo && $0.original != nil } }
  var remaining: Int { max(0, Self.limit - items.count - preparing) }

  func add(_ picked: [PhotosPickerItem]) {
    for item in picked {
      prepare {
        guard let media = try await item.loadTransferable(type: PickedMedia.self) else {
          throw MediaPreparationError.unreadable
        }
        return try await media.prepare()
      }
    }
  }

  func add(dropped: [PickedMedia]) {
    for media in dropped {
      prepare { try await media.prepare() }
    }
  }

  func add(files: [URL]) {
    for url in files {
      prepare { try MediaPreparer.prepareFile(at: url) }
    }
  }

  /// The camera deletes its file once dismissed, so it is copied first.
  func add(capturedVideo url: URL) {
    guard let media = try? PickedMedia(copying: url, kind: .video) else {
      error = MediaPreparationError.unreadable.errorDescription
      return
    }
    add(dropped: [media])
  }

  func add(capturedPhoto image: UIImage) {
    guard let jpeg = image.jpegData(compressionQuality: 0.95) else { return }
    prepare { try Self.preparePhoto(jpeg) }
  }

  func addFromPasteboard() {
    for image in UIPasteboard.general.images ?? [] {
      add(capturedPhoto: image)
    }
  }

  func remove(_ id: UUID) {
    items.first { $0.id == id }?.discard()
    items.removeAll { $0.id == id }
  }

  /// Hands the items to a send and resets the composer.
  func take() -> [PreparedAttachment] {
    defer {
      items = []
      includeLocation = false
    }
    return items
  }

  private func prepare(_ load: @escaping @Sendable () async throws -> PreparedAttachment) {
    guard remaining > 0 else {
      error = AttachmentSendError.tooMany.errorDescription
      return
    }
    preparing += 1
    Task {
      defer { preparing -= 1 }
      do {
        let item = try await Task.detached(priority: .userInitiated) { try await load() }.value
        items.append(item)
      } catch let failure as MediaPreparationError {
        error = failure.errorDescription
      } catch {
        self.error = MediaPreparationError.unreadable.errorDescription
      }
    }
  }

  nonisolated private static func preparePhoto(_ jpeg: Data) throws -> PreparedAttachment {
    let workspace = try MediaPreparer.makeWorkspace()
    defer { try? FileManager.default.removeItem(at: workspace) }
    let url = workspace.appendingPathComponent("photo.jpg")
    try jpeg.write(to: url, options: [.completeFileProtectionUntilFirstUserAuthentication])
    return try MediaPreparer.preparePhoto(at: url)
  }
}
