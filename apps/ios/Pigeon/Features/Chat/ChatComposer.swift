import PigeonFFI
import SwiftUI

struct ChatComposer: View {
  @Binding var draft: String
  @Binding var replyTarget: ChatMessage?
  var focus: FocusState<Bool>.Binding
  let linkPreview: LinkPreviewDraft
  let attachments: ComposerAttachments

  var enabled = true
  var disabledMessage: String?
  /// The original text while the composer edits a sent message.
  var editingText: String?
  var onCancelEdit: () -> Void = {}
  /// Returns whether the text was taken. The composer keeps it otherwise.
  let onSend: (String, ChatMessage?, MessageLinkPreview?) -> Bool

  var body: some View {
    VStack(spacing: 6) {
      if let editingText {
        EditingComposerBanner(original: editingText, onCancel: onCancelEdit)
      } else if let replyTarget {
        ReplyComposerPreview(message: replyTarget) {
          self.replyTarget = nil
        }
      }
      ComposerLinkPreview(draft: linkPreview)
        .frame(maxWidth: .infinity, alignment: .leading)
      ComposerAttachmentBar(attachments: attachments)
      inputRow
      if let error = attachments.error {
        Text(error)
          .font(.caption)
          .foregroundStyle(.red)
          .frame(maxWidth: .infinity, alignment: .leading)
          .onTapGesture { attachments.error = nil }
      }
      if !enabled, let disabledMessage {
        Text(disabledMessage)
          .font(.caption)
          .foregroundStyle(.secondary)
          .frame(maxWidth: .infinity, alignment: .leading)
      }
    }
    .padding()
    .animation(.snappy, value: linkPreview.state)
    .onChange(of: draft) { _, text in
      if editingText == nil { linkPreview.update(for: text) } else { linkPreview.reset() }
    }
  }

  private var inputRow: some View {
    HStack(spacing: 4) {
      AttachButton(attachments: attachments, enabled: enabled)
      TextField(enabled ? "Message" : "Waiting for acceptance", text: $draft, axis: .vertical)
        .focused(focus)
        .textFieldStyle(.plain)
        .lineLimit(1...4)
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .background(Capsule().fill(.fill.tertiary))
        .disabled(!enabled)
      sendButton
    }
  }

  private var trimmedDraft: String {
    draft.trimmingCharacters(in: .whitespacesAndNewlines)
  }

  private var canSend: Bool {
    enabled && !attachments.isBusy && (!trimmedDraft.isEmpty || !attachments.isEmpty)
  }

  private var sendButton: some View {
    Button {
      guard canSend,
        onSend(trimmedDraft, replyTarget, linkPreview.preview(for: trimmedDraft))
      else { return }
      draft = ""
      replyTarget = nil
      linkPreview.reset()
    } label: {
      Image(systemName: editingText == nil ? "paperplane.fill" : "checkmark")
        .font(.system(size: 15, weight: .semibold))
        .foregroundStyle(.white)
        .frame(width: 38, height: 38)
        .background(Capsule().fill(Color.accentColor))
        .frame(width: 44, height: 44)
        .contentShape(Rectangle())
    }
    .disabled(!canSend)
    .opacity(canSend ? 1 : 0.45)
    .accessibilityLabel(editingText == nil ? "Send message" : "Save edit")
  }
}

private struct ReplyComposerPreview: View {
  let message: ChatMessage
  let onDismiss: () -> Void

  var body: some View {
    HStack(spacing: 7) {
      RoundedRectangle(cornerRadius: 2, style: .continuous)
        .fill(Color.accentColor)
        .frame(width: 3, height: 16)
      Text("Replying")
        .font(.caption2.weight(.semibold))
        .foregroundStyle(.tint)
      Text(message.replySnippetText)
        .font(.caption2)
        .foregroundStyle(.secondary)
        .lineLimit(1)
      Spacer(minLength: 4)
      Button(action: onDismiss) {
        Image(systemName: "xmark.circle.fill")
          .font(.caption)
          .foregroundStyle(.secondary)
          .frame(width: 44, height: 44)
          .contentShape(Rectangle())
      }
      .buttonStyle(.plain)
      .accessibilityLabel("Cancel reply")
      .padding(.vertical, -14)
    }
    .padding(.horizontal, 9)
    .padding(.vertical, 5)
    .background(
      .fill.quaternary,
      in: RoundedRectangle(cornerRadius: 8, style: .continuous)
    )
  }
}
