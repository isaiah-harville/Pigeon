import QuickLook
import SwiftUI

/// An attachment someone tapped to open.
struct AttachmentViewerRequest: Identifiable, Equatable {
  let attachment: MessageAttachment
  let location: AttachmentLocation

  var id: String { attachment.id }
}

extension View {
  /// Opens a stored file in Quick Look, where it can be shared. An image over
  /// the decode cap opens only in the share sheet, so nothing decodes it in
  /// Pigeon. Photos and videos open in the chat's Photos pager instead.
  func attachmentViewer(_ request: Binding<AttachmentViewerRequest?>) -> some View {
    modifier(AttachmentViewerModifier(request: request))
  }
}

private struct AttachmentViewerModifier: ViewModifier {
  @Environment(SessionManager.self) private var session
  @Binding var request: AttachmentViewerRequest?
  @State private var previewURL: URL?
  @State private var shareURL: ShareItem?
  @State private var failed = false

  func body(content: Content) -> some View {
    content
      .onChange(of: request) {
        guard let request else { return }
        self.request = nil
        Task { await open(request) }
      }
      .quickLookPreview($previewURL)
      .onChange(of: previewURL) { old, new in
        if new == nil, let old { session.discardViewingCopy(old) }
      }
      .sheet(item: $shareURL) { item in
        ActivityView(url: item.url)
          .onDisappear { session.discardViewingCopy(item.url) }
      }
      .alert("Can't Open Attachment", isPresented: $failed) {
        Button("OK", role: .cancel) {}
      } message: {
        Text("Pigeon couldn't read this attachment on your phone.")
      }
  }

  private func open(_ request: AttachmentViewerRequest) async {
    let attachment = request.attachment
    guard let url = try? await session.viewingCopy(of: attachment) else {
      failed = true
      return
    }
    if attachment.mediaType.hasPrefix("image/") {
      shareURL = ShareItem(url: url)
    } else {
      previewURL = url
    }
  }
}

struct ShareItem: Identifiable {
  let url: URL
  var id: URL { url }
}

struct ActivityView: UIViewControllerRepresentable {
  let url: URL

  func makeUIViewController(context _: Context) -> UIActivityViewController {
    UIActivityViewController(activityItems: [url], applicationActivities: nil)
  }

  func updateUIViewController(_: UIActivityViewController, context _: Context) {}
}

/// A photo with pinch and double-tap zoom. Panning works only while zoomed,
/// so a pager around it still swipes.
struct ZoomableImage: View {
  let image: UIImage?
  @State private var scale: CGFloat = 1
  @State private var settledScale: CGFloat = 1
  @State private var offset: CGSize = .zero
  @State private var settledOffset: CGSize = .zero

  var body: some View {
    GeometryReader { proxy in
      Group {
        if let image {
          Image(uiImage: image)
            .resizable()
            .scaledToFit()
            .scaleEffect(scale)
            .offset(offset)
            .gesture(magnify)
            .simultaneousGesture(pan, including: scale > 1 ? .all : .subviews)
            .onTapGesture(count: 2) { toggleZoom() }
            .accessibilityLabel("Photo")
            .accessibilityAddTraits(.isImage)
        } else {
          ProgressView().tint(.white)
        }
      }
      .frame(width: proxy.size.width, height: proxy.size.height)
    }
  }

  private var magnify: some Gesture {
    MagnifyGesture()
      .onChanged { value in scale = min(6, max(1, settledScale * value.magnification)) }
      .onEnded { _ in
        settledScale = scale
        if scale == 1 { resetOffset() }
      }
  }

  private var pan: some Gesture {
    DragGesture()
      .onChanged { value in
        guard scale > 1 else { return }
        offset = CGSize(
          width: settledOffset.width + value.translation.width,
          height: settledOffset.height + value.translation.height)
      }
      .onEnded { _ in settledOffset = offset }
  }

  private func toggleZoom() {
    withAnimation(.spring(duration: 0.3)) {
      if scale > 1 {
        scale = 1
        settledScale = 1
        resetOffset()
      } else {
        scale = 2.5
        settledScale = 2.5
      }
    }
  }

  private func resetOffset() {
    offset = .zero
    settledOffset = .zero
  }
}
