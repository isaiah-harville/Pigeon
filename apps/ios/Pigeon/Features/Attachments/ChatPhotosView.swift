import SwiftUI

/// A chat's Photos: every photo and video sent in it, newest first.
struct ChatPhotosView: View {
  @Environment(\.dismiss) private var dismiss
  let title: String
  let photos: [ChatPhoto]
  let senderName: (ChatPhoto) -> String
  let onJump: (ChatPhoto) -> Void

  @State private var opened: PhotoPagerStart?

  private let columns = [GridItem(.adaptive(minimum: 104), spacing: 2)]

  var body: some View {
    NavigationStack {
      Group {
        if photos.isEmpty {
          ContentUnavailableView(
            "No Photos Yet", systemImage: "photo.on.rectangle",
            description: Text("Photos and videos sent in this chat appear here."))
        } else {
          grid
        }
      }
      .navigationTitle(title)
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .cancellationAction) {
          Button("Done") { dismiss() }
        }
      }
      .fullScreenCover(item: $opened) { start in
        PhotoPager(photos: photos, startID: start.id, senderName: senderName) { photo in
          opened = nil
          dismiss()
          onJump(photo)
        }
      }
    }
  }
}

extension ChatPhotosView {
  private var grid: some View {
    ScrollView {
      LazyVGrid(columns: columns, spacing: 2) {
        ForEach(photos) { photo in
          Button {
            opened = PhotoPagerStart(id: photo.id)
          } label: {
            PhotoGridCell(photo: photo)
          }
          .buttonStyle(.plain)
          .accessibilityLabel(photo.attachment.kind == .video ? "Video" : "Photo")
          .accessibilityValue(senderName(photo))
        }
      }
    }
  }
}

/// Scrolls a chat to the message a Photos viewer asked to jump to.
struct ScrollJump<Target: Hashable>: ViewModifier {
  @Binding var target: Target?
  let proxy: ScrollViewProxy

  func body(content: Content) -> some View {
    content.onChange(of: target) {
      guard let target else { return }
      withAnimation { proxy.scrollTo(target, anchor: .center) }
      self.target = nil
    }
  }
}

struct PhotoPagerStart: Identifiable {
  let id: String
}

private struct PhotoGridCell: View {
  let photo: ChatPhoto

  var body: some View {
    Color.clear
      .aspectRatio(1, contentMode: .fit)
      .overlay {
        if let image = ThumbnailCache.image(photo.attachment) {
          Image(uiImage: image).resizable().scaledToFill()
        } else {
          Image(systemName: "photo")
            .font(.title2)
            .foregroundStyle(.secondary)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(.fill.tertiary)
        }
      }
      .overlay(alignment: .bottomLeading) {
        if photo.attachment.kind == .video {
          VideoBadge(durationMilliseconds: photo.attachment.durationMilliseconds).padding(4)
        }
      }
      .clipped()
      .contentShape(Rectangle())
  }
}
