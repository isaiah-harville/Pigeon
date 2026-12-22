import CryptoKit
import Foundation
import PigeonFFI

/// A photo, video, or file in a message, as history stores it. `pointer` is
/// the encoded `AttachmentPointer` once the blobs are on a relay; it holds the
/// attachment key, so it lives only in the sealed history. Name, type, size,
/// dimensions, and thumbnail are the sender's claims.
nonisolated struct MessageAttachment: Identifiable, Equatable, Codable, Sendable {
  enum Kind: Equatable, Sendable {
    case photo
    case video
    case file
  }

  enum State: String, Codable, Sendable {
    /// Ours, sealed locally, not yet on a relay.
    case uploading
    case uploadFailed = "upload_failed"
    /// On a relay and not fetched yet.
    case remote
    /// Sealed in the media store.
    case stored
    case fetchFailed = "fetch_failed"
    /// Fetched and verified, but sealing it to disk failed.
    case saveFailed = "save_failed"
    /// The relay no longer has it: expired or fetched too often.
    case missing
  }

  /// The media store key: `local-<uuid>` before upload, then `id(of:)`, so
  /// every reader of a message names its media alike.
  var id: String
  let mediaType: String
  let fileName: String?
  let size: UInt64
  let width: UInt32
  let height: UInt32
  let durationMilliseconds: UInt32
  var thumbnail: Data
  var pointer: Data?
  var state: State

  var kind: Kind {
    if mediaType.hasPrefix("image/") { return .photo }
    if mediaType.hasPrefix("video/") { return .video }
    return .file
  }

  /// Whether retrying this attachment means uploading or fetching it.
  var needsRetry: Bool {
    switch state {
    case .uploadFailed, .fetchFailed, .saveFailed: true
    case .uploading, .remote, .stored, .missing: false
    }
  }

  init(
    id: String, mediaType: String, fileName: String?, size: UInt64, width: UInt32,
    height: UInt32, durationMilliseconds: UInt32, thumbnail: Data, pointer: Data?, state: State
  ) {
    self.id = id
    self.mediaType = mediaType
    self.fileName = fileName
    self.size = size
    self.width = width
    self.height = height
    self.durationMilliseconds = durationMilliseconds
    self.thumbnail = thumbnail
    self.pointer = pointer
    self.state = state
  }

  /// A received attachment, not fetched yet.
  init(received pointer: PigeonAttachmentPointer) {
    self.init(
      id: Self.id(of: pointer), mediaType: pointer.mediaType, fileName: pointer.fileName,
      size: pointer.size, width: pointer.width, height: pointer.height,
      durationMilliseconds: pointer.durationMilliseconds, thumbnail: pointer.thumbnail,
      pointer: pointer.encoded, state: .remote)
  }

  /// SHA-256 over the whole encoded pointer, so two pointers that share a
  /// chunk never share stored media. The pointer holds every locator and the
  /// key.
  static func id(of pointer: PigeonAttachmentPointer) -> String {
    id(ofPointer: pointer.encoded)
  }

  static func id(ofPointer encoded: Data) -> String {
    var hash = SHA256()
    hash.update(data: Data(mediaIDDomain.utf8))
    hash.update(data: encoded)
    return Data(hash.finalize()).hexEncoded
  }

  private static let mediaIDDomain = "pigeon/attachment-media-id/v1"

  static func localID() -> String {
    "local-\(UUID().uuidString.lowercased())"
  }
}

nonisolated extension MessageAttachment {
  /// Earlier builds named received media by the first chunk locator. An entry
  /// with no media on disk yet takes `id(of:)`; a stored one keeps the name
  /// its media is saved under.
  init(from decoder: any Decoder) throws {
    let container = try decoder.container(keyedBy: CodingKeys.self)
    id = try container.decode(String.self, forKey: .id)
    mediaType = try container.decode(String.self, forKey: .mediaType)
    fileName = try container.decodeIfPresent(String.self, forKey: .fileName)
    size = try container.decode(UInt64.self, forKey: .size)
    width = try container.decode(UInt32.self, forKey: .width)
    height = try container.decode(UInt32.self, forKey: .height)
    durationMilliseconds = try container.decode(UInt32.self, forKey: .durationMilliseconds)
    thumbnail = try container.decode(Data.self, forKey: .thumbnail)
    pointer = try container.decodeIfPresent(Data.self, forKey: .pointer)
    state = try container.decode(State.self, forKey: .state)
    switch state {
    case .remote, .fetchFailed, .saveFailed, .missing:
      if let encoded = pointer, let decoded = try? PigeonAttachmentPointer(encoded: encoded) {
        id = Self.id(of: decoded)
      }
    case .uploading, .uploadFailed, .stored: break
    }
  }
}

nonisolated extension Array where Element == MessageAttachment {
  /// The notification and chat-list line for a message with no text.
  var summary: String {
    guard let first else { return "" }
    let label: String
    switch first.kind {
    case .photo: label = count == 1 ? "Photo" : "\(count) photos"
    case .video: label = count == 1 ? "Video" : "\(count) attachments"
    case .file: label = count == 1 ? (first.fileName ?? "File") : "\(count) attachments"
    }
    if first.kind == .photo, contains(where: { $0.kind != .photo }) {
      return "\(count) attachments"
    }
    return label
  }

  /// A message's text, or the summary of its attachments when it has none.
  func previewLine(text: String) -> String {
    text.isEmpty ? summary : text
  }

  func pointers() throws -> [PigeonAttachmentPointer] {
    try map { attachment in
      guard let pointer = attachment.pointer else { throw MediaStoreError.notFound }
      return try PigeonAttachmentPointer(encoded: pointer)
    }
  }
}
