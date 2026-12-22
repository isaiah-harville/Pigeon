import AVFoundation
import CoreGraphics
import Foundation
import UniformTypeIdentifiers

nonisolated enum MediaPreparationError: LocalizedError, Equatable {
  case unreadable
  case tooLarge
  case videoTooLong

  var errorDescription: String? {
    switch self {
    case .unreadable: "Pigeon couldn't read this item."
    case .tooLarge: "This file is too large to send. Attachments can be up to 100 MB."
    case .videoTooLong:
      "This video is too long to send. Videos can be up to 100 MB after compression."
    }
  }
}

/// One attachment ready to send: a plaintext file in a temporary directory
/// and what its pointer will claim. A photo also keeps its original bytes,
/// sent instead when the sender includes the location.
nonisolated struct PreparedAttachment: Identifiable, Sendable {
  struct Variant: Sendable {
    let url: URL
    let mediaType: String
    let size: UInt64
    let width: UInt32
    let height: UInt32
  }

  let id = UUID()
  let kind: MessageAttachment.Kind
  let stripped: PreparedAttachment.Variant
  let original: PreparedAttachment.Variant?
  let fileName: String?
  let durationMilliseconds: UInt32
  let thumbnail: Data

  func variant(includingLocation: Bool) -> Variant {
    includingLocation ? (original ?? stripped) : stripped
  }

  func discard() {
    try? FileManager.default.removeItem(at: stripped.url.deletingLastPathComponent())
  }
}

/// Turns picked photos, videos, and files into `PreparedAttachment`s:
/// photos re-encoded as metadata-free JPEG, videos exported to HEVC 1080p
/// without metadata, and files as they are.
nonisolated enum MediaPreparer {
  static let maximumBytes: UInt64 = 100 * 1024 * 1024
  static let maximumPhotoEdge = 4096
  static let photoQuality = 0.85

  /// A photo at `source`. Larger than the full decode cap, or not an image,
  /// it is sent as a file.
  static func preparePhoto(at source: URL) throws -> PreparedAttachment {
    let workspace = try makeWorkspace()
    let original = try copy(source, into: workspace, name: "original")
    guard let image = BoundedImage.decode(url: original, limit: .full, maxPixelSize: 640),
      let size = BoundedImage.size(url: original, limit: .full)
    else {
      try? FileManager.default.removeItem(at: workspace)
      return try prepareFile(at: source)
    }
    let reencoded = try reencodedPhoto(from: original, into: workspace)
    let originalType = UTType(filenameExtension: source.pathExtension)?.preferredMIMEType
    return PreparedAttachment(
      kind: .photo, stripped: reencoded,
      original: PreparedAttachment.Variant(
        url: original, mediaType: originalType ?? "image/jpeg", size: try fileSize(original),
        width: UInt32(size.width), height: UInt32(size.height)),
      fileName: nil, durationMilliseconds: 0, thumbnail: thumbnail(image))
  }

  /// The photo at `source` as a JPEG with no metadata, its long edge at most
  /// 4,096 px.
  static func reencodedPhoto(from source: URL, into workspace: URL) throws
    -> PreparedAttachment.Variant
  {
    guard
      let image = BoundedImage.decode(url: source, limit: .full, maxPixelSize: maximumPhotoEdge),
      let jpeg = BoundedImage.jpeg(image, quality: photoQuality)
    else { throw MediaPreparationError.unreadable }
    let url = workspace.appendingPathComponent("photo.jpg")
    try write(jpeg, to: url)
    return PreparedAttachment.Variant(
      url: url, mediaType: "image/jpeg", size: UInt64(jpeg.count),
      width: UInt32(image.width), height: UInt32(image.height))
  }

  static func prepareVideo(at source: URL) async throws -> PreparedAttachment {
    let workspace = try makeWorkspace()
    let output = workspace.appendingPathComponent("video.mp4")
    do {
      try await exportVideo(source, to: output)
    } catch {
      try? FileManager.default.removeItem(at: workspace)
      throw MediaPreparationError.unreadable
    }
    let size = try fileSize(output)
    guard size <= maximumBytes else {
      try? FileManager.default.removeItem(at: workspace)
      throw MediaPreparationError.videoTooLong
    }
    let exported = AVURLAsset(url: output)
    let duration = (try? await exported.load(.duration)).map(CMTimeGetSeconds) ?? 0
    var width: UInt32 = 0
    var height: UInt32 = 0
    if let track = try? await exported.loadTracks(withMediaType: .video).first,
      let (natural, transform) = try? await track.load(.naturalSize, .preferredTransform)
    {
      let rotated = CGRect(origin: .zero, size: natural).applying(transform).size
      width = UInt32(abs(rotated.width).rounded())
      height = UInt32(abs(rotated.height).rounded())
    }
    let generator = AVAssetImageGenerator(asset: exported)
    generator.appliesPreferredTrackTransform = true
    generator.maximumSize = CGSize(width: 320, height: 320)
    let frame = try? await generator.image(at: .zero).image
    return PreparedAttachment(
      kind: .video,
      stripped: PreparedAttachment.Variant(
        url: output, mediaType: "video/mp4", size: size, width: width, height: height),
      original: nil, fileName: nil,
      durationMilliseconds: UInt32(max(0, min(duration * 1_000, Double(UInt32.max)))),
      thumbnail: frame.map(thumbnail) ?? Data())
  }

  /// HEVC 1080p with every metadata item removed, location included.
  private static func exportVideo(_ source: URL, to output: URL) async throws {
    let preset =
      AVAssetExportSession.allExportPresets().contains(AVAssetExportPresetHEVC1920x1080)
      ? AVAssetExportPresetHEVC1920x1080 : AVAssetExportPreset1920x1080
    guard let export = AVAssetExportSession(asset: AVURLAsset(url: source), presetName: preset)
    else { throw MediaPreparationError.unreadable }
    export.metadata = []
    export.metadataItemFilter = .forSharing()
    try await export.export(to: output, as: .mp4)
  }

  /// A file as it is, with its name and a type from its extension.
  static func prepareFile(at source: URL) throws -> PreparedAttachment {
    let workspace = try makeWorkspace()
    let name = sanitizedFileName(source.lastPathComponent)
    let url = try copy(source, into: workspace, name: name)
    let size = try fileSize(url)
    guard size <= maximumBytes else {
      try? FileManager.default.removeItem(at: workspace)
      throw MediaPreparationError.tooLarge
    }
    let type = UTType(filenameExtension: url.pathExtension)
    let mediaType = type?.preferredMIMEType ?? "application/octet-stream"
    var preview = Data()
    var dimensions = (width: 0, height: 0)
    if type?.conforms(to: .image) == true,
      let image = BoundedImage.decode(url: url, limit: .full, maxPixelSize: 640)
    {
      preview = thumbnail(image)
      dimensions = BoundedImage.size(url: url, limit: .full) ?? (0, 0)
    }
    return PreparedAttachment(
      kind: .file,
      stripped: PreparedAttachment.Variant(
        url: url, mediaType: mediaType, size: size, width: UInt32(dimensions.width),
        height: UInt32(dimensions.height)),
      original: nil, fileName: name, durationMilliseconds: 0, thumbnail: preview)
  }

  /// A name safe to show and to use as the last path component of a file
  /// Pigeon creates: no separators, NUL, or control characters, at most 255
  /// bytes, never empty or a dot name.
  static func sanitizedFileName(_ name: String) -> String {
    let cleaned = String(
      name.unicodeScalars.filter { scalar in
        scalar != "/" && scalar != "\\" && scalar != ":" && scalar.value >= 0x20
          && scalar.value != 0x7F
      }
    )
    .trimmingCharacters(in: .whitespaces)
    var result = ""
    for character in cleaned {
      guard result.utf8.count + String(character).utf8.count <= 255 else { break }
      result.append(character)
    }
    if result.isEmpty || result == "." || result == ".." || result.hasPrefix(".") {
      return "Attachment" + (result.isEmpty || result == "." || result == ".." ? "" : result)
    }
    return result
  }

  private static func thumbnail(_ image: CGImage) -> Data {
    BoundedImage.thumbnail(image, maxBytes: ThumbnailBudget.maximumThumbnailBytes)
  }

  /// Where plaintext waits while it is prepared or fetched. Launch clears
  /// both.
  static let temporaryDirectories = [
    FileManager.default.temporaryDirectory.appendingPathComponent("Outgoing", isDirectory: true),
    FileManager.default.temporaryDirectory.appendingPathComponent("Incoming", isDirectory: true),
  ]

  static func makeWorkspace() throws -> URL {
    let url = temporaryDirectories[0]
      .appendingPathComponent(UUID().uuidString, isDirectory: true)
    try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
    return url
  }

  private static func copy(_ source: URL, into workspace: URL, name: String) throws -> URL {
    let scoped = source.startAccessingSecurityScopedResource()
    defer { if scoped { source.stopAccessingSecurityScopedResource() } }
    let destination = workspace.appendingPathComponent(name)
    do {
      try FileManager.default.copyItem(at: source, to: destination)
    } catch {
      throw MediaPreparationError.unreadable
    }
    return destination
  }

  private static func write(_ data: Data, to url: URL) throws {
    do {
      try data.write(to: url, options: [.completeFileProtectionUntilFirstUserAuthentication])
    } catch {
      throw MediaPreparationError.unreadable
    }
  }

  private static func fileSize(_ url: URL) throws -> UInt64 {
    guard
      let size = try? FileManager.default.attributesOfItem(atPath: url.path)[.size] as? NSNumber
    else { throw MediaPreparationError.unreadable }
    return size.uint64Value
  }
}
