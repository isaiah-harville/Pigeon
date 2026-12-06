import SwiftUI

/// What a chat shows over its timeline: Quick Look for a file, the photo
/// pager for a photo or video, or the Photos grid.
struct ChatMediaPresentation {
  var viewer: AttachmentViewerRequest?
  var pager: PhotoPagerStart?
  var showsPhotos = false

  mutating func open(_ attachment: MessageAttachment, at location: AttachmentLocation) {
    if attachment.kind == .file {
      viewer = AttachmentViewerRequest(attachment: attachment, location: location)
    } else {
      pager = PhotoPagerStart(id: attachment.id)
    }
  }
}

extension View {
  /// `photos` is read when a viewer opens, so it reflects history at that moment.
  func chatMedia(
    _ media: Binding<ChatMediaPresentation>, photos: @autoclosure @escaping () -> [ChatPhoto],
    senderName: @escaping (ChatPhoto) -> String, onJump: @escaping (ChatPhoto) -> Void
  ) -> some View {
    attachmentViewer(media.viewer)
      .sheet(isPresented: media.showsPhotos) {
        ChatPhotosView(title: "Photos", photos: photos(), senderName: senderName, onJump: onJump)
      }
      .fullScreenCover(item: media.pager) { start in
        PhotoPager(photos: photos(), startID: start.id, senderName: senderName) { photo in
          media.wrappedValue.pager = nil
          onJump(photo)
        }
      }
  }
}
