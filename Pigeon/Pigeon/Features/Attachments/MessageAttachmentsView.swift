import SwiftUI
import UniformTypeIdentifiers

/// A message's photos and videos as tiles and its files as rows, each with
/// its transfer state.
struct MessageAttachmentsView: View {
  @Environment(SessionManager.self) private var session
  let attachments: [MessageAttachment]
  let location: AttachmentLocation
  let mine: Bool
  let onOpen: (MessageAttachment) -> Void
  let onRetryUpload: () -> Void

  private var tiles: [MessageAttachment] {
    attachments.filter { $0.kind != .file && ThumbnailCache.image($0) != nil }
  }

  private var rows: [MessageAttachment] {
    attachments.filter { $0.kind == .file || ThumbnailCache.image($0) == nil }
  }

  var body: some View {
    VStack(alignment: mine ? .trailing : .leading, spacing: 4) {
      if tiles.count == 1, let only = tiles.first {
        tile(only, size: Self.singleSize(only))
      } else if !tiles.isEmpty {
        LazyVGrid(
          columns: [GridItem(.fixed(118), spacing: 4), GridItem(.fixed(118), spacing: 4)],
          spacing: 4
        ) {
          ForEach(tiles) { attachment in
            tile(attachment, size: CGSize(width: 118, height: 118))
          }
        }
        .frame(width: 240)
      }
      ForEach(rows) { attachment in
        FileAttachmentRow(
          attachment: attachment, mine: mine,
          progress: session.attachmentTransfers.progress[attachment.id]
        ) { act(on: attachment) }
      }
    }
  }

  private func tile(_ attachment: MessageAttachment, size: CGSize) -> some View {
    MediaAttachmentTile(
      attachment: attachment, size: size,
      progress: session.attachmentTransfers.progress[attachment.id],
      transferring: session.attachmentTransfers.isActive(attachment.id)
    ) { act(on: attachment) }
    .onAppear {
      if attachment.kind == .photo, attachment.state == .remote {
        session.fetchAttachment(attachment, at: location)
      }
    }
  }

  private func act(on attachment: MessageAttachment) {
    switch attachment.state {
    case .stored: onOpen(attachment)
    case .uploadFailed: onRetryUpload()
    case .remote, .fetchFailed, .saveFailed: session.fetchAttachment(attachment, at: location)
    case .uploading, .missing: break
    }
  }

  private static func singleSize(_ attachment: MessageAttachment) -> CGSize {
    let width: CGFloat = 220
    guard attachment.width > 0, attachment.height > 0 else {
      return CGSize(width: width, height: width)
    }
    let ratio = min(1.6, max(0.6, CGFloat(attachment.height) / CGFloat(attachment.width)))
    return CGSize(width: width, height: (width * ratio).rounded())
  }
}

/// Decoded pointer thumbnails, each decoded once through the 1,024 px cap.
/// A thumbnail that does not decode shows its attachment as a file.
@MainActor
enum ThumbnailCache {
  private static let images = NSCache<NSString, UIImage>()
  private static var failed: Set<String> = []

  static func image(_ attachment: MessageAttachment) -> UIImage? {
    image(attachment.thumbnail, key: attachment.id)
  }

  static func image(_ data: Data, key: String) -> UIImage? {
    if let cached = images.object(forKey: key as NSString) { return cached }
    guard !data.isEmpty, !failed.contains(key),
      let decoded = BoundedImage.decode(data, limit: .thumbnail, maxPixelSize: nil)
    else {
      failed.insert(key)
      return nil
    }
    let image = UIImage(cgImage: decoded)
    images.setObject(image, forKey: key as NSString)
    return image
  }
}

struct AttachmentThumbnail: View {
  let data: Data

  var body: some View {
    if let image = ThumbnailCache.image(data, key: "preview-\(data.hashValue)") {
      Image(uiImage: image).resizable().scaledToFill()
    } else {
      Rectangle().fill(.fill.tertiary)
    }
  }
}

struct VideoBadge: View {
  let durationMilliseconds: UInt32

  var body: some View {
    Label {
      Text(Duration.milliseconds(durationMilliseconds), format: .time(pattern: .minuteSecond))
    } icon: {
      Image(systemName: "play.fill")
    }
    .font(.caption2.weight(.semibold).monospacedDigit())
    .foregroundStyle(.white)
    .padding(.horizontal, 6)
    .padding(.vertical, 3)
    .background(.black.opacity(0.55), in: Capsule())
    .accessibilityLabel("Video")
  }
}

private struct MediaAttachmentTile: View {
  let attachment: MessageAttachment
  let size: CGSize
  let progress: Double?
  let transferring: Bool
  let action: () -> Void

  var body: some View {
    Button(action: action) {
      ZStack {
        if let image = ThumbnailCache.image(attachment) {
          Image(uiImage: image).resizable().scaledToFill()
        }
        overlay
      }
      .frame(width: size.width, height: size.height)
      .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
      .overlay(alignment: .bottomLeading) {
        if attachment.kind == .video {
          VideoBadge(durationMilliseconds: attachment.durationMilliseconds).padding(6)
        }
      }
    }
    .buttonStyle(.plain)
    .disabled(attachment.state == .uploading || attachment.state == .missing)
    .accessibilityLabel(attachment.kind == .video ? "Video" : "Photo")
    .accessibilityValue(AttachmentStatusText.describe(attachment, transferring: transferring))
  }

  @ViewBuilder
  private var overlay: some View {
    if transferring || attachment.state == .uploading {
      ProgressRing(progress: progress)
    } else {
      switch attachment.state {
      case .uploadFailed, .fetchFailed, .saveFailed:
        StatusCapsule(text: "Retry", systemImage: "arrow.clockwise")
      case .missing:
        Color.black.opacity(0.45)
        VStack(spacing: 4) {
          Image(systemName: "clock.badge.xmark")
          Text("No longer available").multilineTextAlignment(.center)
        }
        .font(.caption.weight(.semibold))
        .foregroundStyle(.white)
        .padding(8)
      case .remote where attachment.kind == .video:
        StatusCapsule(text: Self.sizeText(attachment.size), systemImage: "arrow.down")
      default:
        EmptyView()
      }
    }
  }

  private static func sizeText(_ size: UInt64) -> String {
    ByteCountFormatter.string(fromByteCount: Int64(size), countStyle: .file)
  }
}

private struct ProgressRing: View {
  let progress: Double?

  var body: some View {
    ZStack {
      Circle().fill(.black.opacity(0.45))
      if let progress {
        Circle()
          .trim(from: 0, to: max(0.03, progress))
          .stroke(.white, style: StrokeStyle(lineWidth: 3, lineCap: .round))
          .rotationEffect(.degrees(-90))
          .padding(6)
          .animation(.easeOut(duration: 0.2), value: progress)
      } else {
        ProgressView().tint(.white)
      }
    }
    .frame(width: 40, height: 40)
  }
}

private struct StatusCapsule: View {
  let text: String
  let systemImage: String

  var body: some View {
    Label(text, systemImage: systemImage)
      .font(.caption.weight(.semibold))
      .foregroundStyle(.white)
      .padding(.horizontal, 10)
      .padding(.vertical, 6)
      .background(.black.opacity(0.55), in: Capsule())
  }
}

enum AttachmentStatusText {
  static func describe(_ attachment: MessageAttachment, transferring: Bool) -> String {
    if transferring { return attachment.state == .uploading ? "Sending" : "Downloading" }
    switch attachment.state {
    case .uploading: return "Sending"
    case .uploadFailed: return "Not sent. Tap to retry."
    case .remote: return attachment.kind == .photo ? "Loading" : "Tap to download"
    case .stored: return ""
    case .fetchFailed: return "Couldn't download. Tap to retry."
    case .saveFailed: return "Couldn't save on this phone. Tap to retry."
    case .missing: return "No longer available"
    }
  }
}

private struct FileAttachmentRow: View {
  let attachment: MessageAttachment
  let mine: Bool
  let progress: Double?
  let action: () -> Void

  var body: some View {
    Button(action: action) {
      HStack(spacing: 10) {
        Image(systemName: "doc.fill")
          .font(.title3)
          .frame(width: 34, height: 40)
          .background(.white.opacity(mine ? 0.18 : 0), in: RoundedRectangle(cornerRadius: 6))
        VStack(alignment: .leading, spacing: 2) {
          Text(attachment.fileName ?? Self.typeName(attachment.mediaType))
            .font(.subheadline.weight(.medium))
            .lineLimit(1)
            .truncationMode(.middle)
          Text(detail)
            .font(.caption)
            .opacity(0.75)
            .lineLimit(1)
        }
        Spacer(minLength: 4)
        trailing
      }
      .foregroundStyle(mine ? .white : .primary)
      .frame(width: 240, alignment: .leading)
      .messageBubble(mine: mine)
    }
    .buttonStyle(.plain)
    .disabled(attachment.state == .uploading || attachment.state == .missing)
  }

  private var detail: String {
    let status = AttachmentStatusText.describe(attachment, transferring: progress != nil)
    let size = ByteCountFormatter.string(fromByteCount: Int64(attachment.size), countStyle: .file)
    let base = "\(Self.typeName(attachment.mediaType)) · \(size)"
    return status.isEmpty ? base : "\(base) · \(status)"
  }

  @ViewBuilder
  private var trailing: some View {
    if let progress {
      ProgressView(value: progress).progressViewStyle(.circular).frame(width: 24)
    } else {
      switch attachment.state {
      case .remote: Image(systemName: "arrow.down.circle")
      case .uploadFailed, .fetchFailed, .saveFailed: Image(systemName: "arrow.clockwise.circle")
      case .uploading: ProgressView().frame(width: 24)
      case .stored, .missing: EmptyView()
      }
    }
  }

  static func typeName(_ mediaType: String) -> String {
    UTType(mimeType: mediaType)?.localizedDescription ?? mediaType
  }
}
