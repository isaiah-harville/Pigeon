import AVKit
import Photos
import SwiftUI

/// Full-screen, swipeable photos and videos of one chat, with zoom, the
/// sender and time, jump to message, save to Photos, and share.
struct PhotoPager: View {
  @Environment(SessionManager.self) private var session
  @Environment(\.dismiss) private var dismiss
  let photos: [ChatPhoto]
  let senderName: (ChatPhoto) -> String
  let onJump: (ChatPhoto) -> Void

  @State private var selection: String
  @State private var notice: String?

  init(
    photos: [ChatPhoto], startID: String, senderName: @escaping (ChatPhoto) -> String,
    onJump: @escaping (ChatPhoto) -> Void
  ) {
    self.photos = photos
    self.senderName = senderName
    self.onJump = onJump
    _selection = State(initialValue: startID)
  }

  private var current: ChatPhoto? { photos.first { $0.id == selection } }

  var body: some View {
    NavigationStack {
      TabView(selection: $selection) {
        ForEach(photos) { photo in
          PhotoPage(photo: photo).tag(photo.id)
        }
      }
      .tabViewStyle(.page(indexDisplayMode: .never))
      .background(Color.black.ignoresSafeArea())
      .toolbar { toolbar }
      .toolbarBackground(.black.opacity(0.6), for: .navigationBar, .bottomBar)
      .toolbarBackground(.visible, for: .navigationBar, .bottomBar)
      .toolbarColorScheme(.dark, for: .navigationBar, .bottomBar)
      .overlay(alignment: .top) {
        if let notice {
          Text(notice)
            .font(.callout.weight(.medium))
            .padding(.horizontal, 14)
            .padding(.vertical, 8)
            .background(.regularMaterial, in: Capsule())
            .padding(.top, 8)
            .transition(.move(edge: .top).combined(with: .opacity))
        }
      }
      .animation(.easeOut(duration: 0.2), value: notice)
    }
  }

  @ToolbarContentBuilder
  private var toolbar: some ToolbarContent {
    ToolbarItem(placement: .cancellationAction) {
      Button("Done") { dismiss() }
    }
    ToolbarItem(placement: .principal) {
      if let current {
        VStack(spacing: 0) {
          Text(senderName(current)).font(.subheadline.weight(.semibold))
          Text(current.date.formatted(date: .abbreviated, time: .shortened))
            .font(.caption)
            .foregroundStyle(.secondary)
        }
      }
    }
    ToolbarItemGroup(placement: .bottomBar) {
      if let current {
        Button {
          onJump(current)
        } label: {
          Label("Show in Chat", systemImage: "bubble.left.and.text.bubble.right")
        }
        Spacer()
        Button {
          Task { await save(current) }
        } label: {
          Label("Save to Photos", systemImage: "square.and.arrow.down")
        }
        .disabled(current.attachment.state != .stored)
        Spacer()
        PhotoShareButton(photo: current)
      }
    }
  }

  private func save(_ photo: ChatPhoto) async {
    guard let url = try? await session.viewingCopy(of: photo.attachment) else {
      show("Pigeon couldn't read this item.")
      return
    }
    defer { session.discardViewingCopy(url) }
    do {
      try await PhotoLibrarySaver.save(url, isVideo: photo.attachment.kind == .video)
      show("Saved to Photos")
    } catch PhotoLibrarySaver.Failure.denied {
      show("Allow Pigeon to add to Photos in Settings to save.")
    } catch {
      show("Couldn't save to Photos.")
    }
  }

  private func show(_ text: String) {
    notice = text
    Task {
      try? await Task.sleep(for: .seconds(2))
      if notice == text { notice = nil }
    }
  }
}

/// Adds a file to the photo library, asking only for add-only access, and
/// only when someone saves.
enum PhotoLibrarySaver {
  enum Failure: Error {
    case denied
  }

  static func save(_ url: URL, isVideo: Bool) async throws {
    let status = await PHPhotoLibrary.requestAuthorization(for: .addOnly)
    guard status == .authorized || status == .limited else { throw Failure.denied }
    try await PHPhotoLibrary.shared().performChanges {
      PHAssetCreationRequest.forAsset()
        .addResource(with: isVideo ? .video : .photo, fileURL: url, options: nil)
    }
  }
}

private struct PhotoShareButton: View {
  @Environment(SessionManager.self) private var session
  let photo: ChatPhoto
  @State private var url: URL?

  var body: some View {
    Group {
      if let url {
        ShareLink(item: url) {
          Label("Share", systemImage: "square.and.arrow.up")
        }
      } else {
        Label("Share", systemImage: "square.and.arrow.up").opacity(0.4)
      }
    }
    .task(id: "\(photo.id)-\(photo.attachment.state.rawValue)") {
      if let url { session.discardViewingCopy(url) }
      url = nil
      guard photo.attachment.state == .stored else { return }
      url = try? await session.viewingCopy(of: photo.attachment)
    }
    .onDisappear {
      if let url { session.discardViewingCopy(url) }
    }
  }
}

/// One page: the thumbnail at once, then the full photo or the video once it
/// is fetched and sealed.
private struct PhotoPage: View {
  @Environment(SessionManager.self) private var session
  let photo: ChatPhoto

  @State private var image: UIImage?
  @State private var player: AVPlayer?
  @State private var playerURL: URL?
  @State private var unreadable = false

  private var attachment: MessageAttachment {
    session.currentAttachment(photo.attachment, at: photo.location)
  }

  var body: some View {
    ZStack {
      if let player {
        VideoPlayer(player: player)
      } else if let image {
        ZoomableImage(image: image)
      } else if let thumbnail = ThumbnailCache.image(photo.attachment) {
        Image(uiImage: thumbnail).resizable().scaledToFit().blur(radius: 6)
      }
      status
    }
    .task(id: attachment.state) { await load() }
    .onDisappear {
      player?.pause()
      if let playerURL { session.discardViewingCopy(playerURL) }
      playerURL = nil
      player = nil
    }
  }

  @ViewBuilder
  private var status: some View {
    if unreadable {
      Label("Pigeon can't show this item. You can still share it.", systemImage: "doc")
        .modifier(PagerNotice())
    } else {
      switch attachment.state {
      case .missing:
        Label("No longer available", systemImage: "clock.badge.xmark").modifier(PagerNotice())
      case .fetchFailed, .saveFailed:
        Button {
          session.fetchAttachment(attachment, at: photo.location)
        } label: {
          Label("Retry", systemImage: "arrow.clockwise").modifier(PagerNotice())
        }
      case .remote, .uploading:
        if image == nil && player == nil { ProgressView().tint(.white) }
      case .uploadFailed, .stored:
        EmptyView()
      }
    }
  }

  private func load() async {
    switch attachment.state {
    case .remote:
      session.fetchAttachment(attachment, at: photo.location)
    case .stored where attachment.kind == .video:
      guard player == nil, let url = try? await session.viewingCopy(of: attachment) else {
        return
      }
      playerURL = url
      player = AVPlayer(url: url)
    case .stored, .uploading, .uploadFailed:
      guard image == nil else { return }
      if let decoded = await session.displayImage(of: attachment, maxPixelSize: 4096) {
        image = UIImage(cgImage: decoded)
      } else if attachment.state == .stored {
        unreadable = true
      }
    case .fetchFailed, .saveFailed, .missing:
      break
    }
  }
}

private struct PagerNotice: ViewModifier {
  func body(content: Content) -> some View {
    content
      .font(.callout.weight(.medium))
      .foregroundStyle(.white)
      .padding(.horizontal, 14)
      .padding(.vertical, 8)
      .background(.black.opacity(0.6), in: Capsule())
  }
}
