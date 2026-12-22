import PhotosUI
import SwiftUI

/// The attach button: photo library, camera, Files, and paste.
struct AttachButton: View {
  let attachments: ComposerAttachments
  var enabled = true

  @State private var showPhotos = false
  @State private var showCamera = false
  @State private var showFiles = false
  @State private var picked: [PhotosPickerItem] = []

  var body: some View {
    Menu {
      Button {
        showPhotos = true
      } label: {
        Label("Photo Library", systemImage: "photo.on.rectangle")
      }
      if UIImagePickerController.isSourceTypeAvailable(.camera) {
        Button {
          showCamera = true
        } label: {
          Label("Camera", systemImage: "camera")
        }
      }
      Button {
        showFiles = true
      } label: {
        Label("Files", systemImage: "folder")
      }
      if UIPasteboard.general.hasImages {
        Button {
          attachments.addFromPasteboard()
        } label: {
          Label("Paste Photo", systemImage: "doc.on.clipboard")
        }
      }
    } label: {
      Image(systemName: "plus")
        .font(.system(size: 17, weight: .semibold))
        .foregroundStyle(.secondary)
        .frame(width: 38, height: 38)
        .background(Circle().fill(.fill.tertiary))
        .frame(width: 44, height: 44)
        .contentShape(Rectangle())
    }
    .disabled(!enabled || attachments.remaining == 0)
    .accessibilityLabel("Attach")
    .photosPicker(
      isPresented: $showPhotos, selection: $picked,
      maxSelectionCount: max(1, attachments.remaining), matching: .any(of: [.images, .videos]),
      preferredItemEncoding: .current
    )
    .onChange(of: picked) {
      guard !picked.isEmpty else { return }
      attachments.add(picked)
      picked = []
    }
    .fileImporter(
      isPresented: $showFiles, allowedContentTypes: [.item], allowsMultipleSelection: true
    ) { result in
      if case .success(let urls) = result { attachments.add(files: urls) }
    }
    .fullScreenCover(isPresented: $showCamera) {
      CameraPicker(attachments: attachments).ignoresSafeArea()
    }
  }
}

/// The attachments waiting in the composer, with the location choice for
/// photos.
struct ComposerAttachmentBar: View {
  @Bindable var attachments: ComposerAttachments

  var body: some View {
    if !attachments.isEmpty || attachments.isBusy {
      VStack(alignment: .leading, spacing: 6) {
        ScrollView(.horizontal, showsIndicators: false) {
          HStack(spacing: 8) {
            ForEach(attachments.items) { item in
              ComposerAttachmentChip(item: item) { attachments.remove(item.id) }
            }
            if attachments.isBusy {
              ProgressView()
                .frame(width: 64, height: 64)
                .background(.fill.tertiary, in: RoundedRectangle(cornerRadius: 10))
                .accessibilityLabel("Preparing attachment")
            }
          }
          .padding(.top, 6)
        }
        if attachments.hasPhotos {
          locationToggle
        }
      }
    }
  }

  private var locationToggle: some View {
    Button {
      attachments.includeLocation.toggle()
    } label: {
      Label(
        attachments.includeLocation ? "Location included" : "Location removed",
        systemImage: attachments.includeLocation ? "location.fill" : "location.slash"
      )
      .font(.caption.weight(.medium))
      .padding(.horizontal, 10)
      .padding(.vertical, 5)
      .background(.fill.tertiary, in: Capsule())
    }
    .buttonStyle(.plain)
    .foregroundStyle(attachments.includeLocation ? Color.accentColor : .secondary)
    .accessibilityHint(
      attachments.includeLocation
        ? "Photos keep their location and camera details. Tap to remove them."
        : "Photos are sent without location or camera details. Tap to include them.")
  }
}

private struct ComposerAttachmentChip: View {
  let item: PreparedAttachment
  let onRemove: () -> Void

  var body: some View {
    ZStack(alignment: .topTrailing) {
      preview
        .frame(width: 64, height: 64)
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
      Button(action: onRemove) {
        Image(systemName: "xmark.circle.fill")
          .symbolRenderingMode(.palette)
          .foregroundStyle(.white, .black.opacity(0.6))
          .font(.system(size: 18))
          .frame(width: 30, height: 30)
          .contentShape(Rectangle())
      }
      .buttonStyle(.plain)
      .accessibilityLabel("Remove attachment")
      .offset(x: 6, y: -6)
    }
  }

  @ViewBuilder
  private var preview: some View {
    if item.kind != .file, !item.thumbnail.isEmpty {
      AttachmentThumbnail(data: item.thumbnail)
        .overlay(alignment: .bottomLeading) {
          if item.kind == .video {
            VideoBadge(durationMilliseconds: item.durationMilliseconds).padding(4)
          }
        }
    } else {
      VStack(spacing: 4) {
        Image(systemName: "doc.fill").font(.title3)
        Text(item.fileName ?? "File")
          .font(.caption2)
          .lineLimit(1)
          .padding(.horizontal, 4)
      }
      .foregroundStyle(.secondary)
      .frame(maxWidth: .infinity, maxHeight: .infinity)
      .background(.fill.tertiary)
    }
  }
}

/// The system camera for a photo or a video to send.
struct CameraPicker: UIViewControllerRepresentable {
  let attachments: ComposerAttachments
  @Environment(\.dismiss) private var dismiss

  func makeUIViewController(context: Context) -> UIImagePickerController {
    let picker = UIImagePickerController()
    picker.sourceType = .camera
    picker.mediaTypes = [UTType.image.identifier, UTType.movie.identifier]
    picker.videoQuality = .typeHigh
    picker.delegate = context.coordinator
    return picker
  }

  func updateUIViewController(_: UIImagePickerController, context _: Context) {}

  func makeCoordinator() -> Coordinator { Coordinator(self) }

  final class Coordinator: NSObject, UIImagePickerControllerDelegate,
    UINavigationControllerDelegate
  {
    private let parent: CameraPicker

    init(_ parent: CameraPicker) { self.parent = parent }

    func imagePickerController(
      _: UIImagePickerController,
      didFinishPickingMediaWithInfo info: [UIImagePickerController.InfoKey: Any]
    ) {
      if let url = info[.mediaURL] as? URL {
        parent.attachments.add(capturedVideo: url)
      } else if let image = info[.originalImage] as? UIImage {
        parent.attachments.add(capturedPhoto: image)
      }
      parent.dismiss()
    }

    func imagePickerControllerDidCancel(_: UIImagePickerController) {
      parent.dismiss()
    }
  }
}
