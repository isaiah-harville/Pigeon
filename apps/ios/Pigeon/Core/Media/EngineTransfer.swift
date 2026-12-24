import Foundation
import PigeonClientSDK

/// Moves attachments between the sealed media store and relays. The engine
/// reads and writes plaintext files, so each one waits in a temporary
/// directory only for its own transfer.
nonisolated struct EngineTransfer: Sendable {
  enum Destination: Sendable {
    case contact(String)
    case group(String)
  }

  let engine: any MessagingClientProtocol
  let store: MediaStore
  let progress: @Sendable (Double) -> Void

  func upload(_ attachment: MessageAttachment, to destination: Destination) async throws
    -> MessageAttachment
  {
    let workspace = try MediaPreparer.makeWorkspace()
    defer { try? FileManager.default.removeItem(at: workspace) }
    let file = workspace.appendingPathComponent("outgoing")
    try store.export(attachment.id, to: file)
    let metadata = AttachmentMetadata(
      mediaType: attachment.mediaType, fileName: attachment.fileName, width: attachment.width,
      height: attachment.height, durationMs: attachment.durationMilliseconds,
      thumbnail: attachment.thumbnail)
    let stored = try await reporting { transfer in
      switch destination {
      case .contact(let member):
        try await engine.uploadAttachment(
          memberId: member, path: file.path, metadata: metadata, transfer: transfer)
      case .group(let group):
        try await engine.uploadGroupAttachment(
          groupId: group, path: file.path, metadata: metadata, transfer: transfer)
      }
    }
    var uploaded = attachment
    uploaded.pointer = stored.pointer
    uploaded.state = .stored
    return uploaded
  }

  /// Fetches and verifies an attachment, then seals it into the media store.
  /// Returns what its message shows next.
  func fetch(_ attachment: MessageAttachment) async -> MessageAttachment.State {
    do {
      guard let received = try [attachment].forEngine().first else { return .fetchFailed }
      let workspace = try MediaPreparer.makeWorkspace()
      defer { try? FileManager.default.removeItem(at: workspace) }
      let file = workspace.appendingPathComponent("incoming")
      try await reporting { transfer in
        try await engine.fetchAttachment(
          attachment: received, path: file.path, transfer: transfer)
      }
      try store.save(attachment.id, from: file)
      return .stored
    } catch MessagingError.Unknown {
      return .missing
    } catch MessagingError.Storage {
      return .saveFailed
    } catch is MediaStoreError {
      return .saveFailed
    } catch {
      return .fetchFailed
    }
  }

  /// A file sent to this phone comes from the relay, because the copy in
  /// history waits for a running sync. A file from another of the user's
  /// devices comes from history first, because that copy outlives the relay's.
  func fetch(_ attachment: MessageAttachment, keptAs place: HistoryFilePlace?) async
    -> (state: MessageAttachment.State, isInHistory: Bool)
  {
    guard let place else { return (await fetch(attachment), false) }
    if place.isFromElsewhere {
      let kept = await fetchKept(attachment, at: place)
      if kept == .stored { return (.stored, true) }
      let state = await fetch(attachment)
      return (state == .missing ? kept : state, false)
    }
    let state = await fetch(attachment)
    guard state == .missing || state == .fetchFailed else { return (state, false) }
    let kept = await fetchKept(attachment, at: place)
    return (kept == .missing ? state : kept, kept == .stored)
  }

  private func fetchKept(
    _ attachment: MessageAttachment, at place: HistoryFilePlace
  ) async -> MessageAttachment.State {
    do {
      let workspace = try MediaPreparer.makeWorkspace()
      defer { try? FileManager.default.removeItem(at: workspace) }
      let file = workspace.appendingPathComponent("incoming")
      try await engine.fetchHistoryAttachment(
        message: place.message, index: place.index, path: file.path)
      try store.save(attachment.id, from: file)
      return .stored
    } catch MessagingError.Unknown {
      return .missing
    } catch {
      return .fetchFailed
    }
  }

  func keep(_ attachment: MessageAttachment, at place: HistoryFilePlace) async throws {
    let workspace = try MediaPreparer.makeWorkspace()
    defer { try? FileManager.default.removeItem(at: workspace) }
    let file = workspace.appendingPathComponent("kept")
    try await Task.detached { [store] in try store.export(attachment.id, to: file) }.value
    try await engine.keepHistoryAttachment(
      message: place.message, index: place.index, path: file.path)
  }

  private func reporting<Value: Sendable>(
    _ work: (PigeonClientSDK.AttachmentTransfer) async throws -> Value
  ) async throws -> Value {
    let transfer = PigeonClientSDK.AttachmentTransfer()
    let progress = progress
    let reports = Task {
      while let done = await transfer.nextProgress() {
        progress(Double(done.done) / Double(max(1, done.total)))
      }
    }
    defer { reports.cancel() }
    return try await withTaskCancellationHandler {
      try await work(transfer)
    } onCancel: {
      transfer.cancel()
    }
  }
}

nonisolated extension ThumbnailBudget {
  private static let locatorFieldBytes = 34
  /// The key, the sizes, and every field's own framing.
  private static let fixedBytes = 96

  /// The most bytes `attachment`'s pointer takes without its thumbnail, on any
  /// of `relays`. A thumbnail is part of what gets uploaded, so it has to fit
  /// before anyone knows which relay takes the attachment.
  static func maximumBaseBytes(
    _ attachment: MessageAttachment, relays: [String], chunkBytes: UInt64
  ) -> Int {
    let chunks = Int((attachment.size + chunkBytes - 1) / max(1, chunkBytes))
    return max(1, chunks) * locatorFieldBytes + (relays.map(\.utf8.count).max() ?? 0)
      + attachment.mediaType.utf8.count + (attachment.fileName?.utf8.count ?? 0) + fixedBytes
  }

  /// Shrinks thumbnails until every pointer fits in one message.
  static func fitted(_ attachments: [MessageAttachment], relays: [String]) -> [MessageAttachment] {
    let chunkBytes = attachmentLimits().chunkBytes
    let thumbnails = fit(
      thumbnails: attachments.map(\.thumbnail),
      baseBytes: attachments.map { attachment in
        maximumBaseBytes(attachment, relays: relays, chunkBytes: chunkBytes)
      },
      limit: maximumPointersBytes, shrink: BoundedImage.shrinkThumbnail)
    return zip(attachments, thumbnails).map { attachment, thumbnail in
      var fitted = attachment
      fitted.thumbnail = thumbnail
      return fitted
    }
  }
}
