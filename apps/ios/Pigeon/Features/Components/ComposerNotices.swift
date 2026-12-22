import SwiftUI

/// Why Send is off, or why an attachment did not go, under the composer of a
/// 1:1 chat or a group.
struct ComposerNotices: View {
  let draft: String
  let attachments: ComposerAttachments

  var body: some View {
    if MessageText.isTooLong(draft) {
      notice("This message is too long. Shorten it, or send it in parts.")
    }
    if let error = attachments.error {
      notice(error)
        .onTapGesture { attachments.error = nil }
    }
  }

  private func notice(_ text: String) -> some View {
    Text(text)
      .font(.caption)
      .foregroundStyle(.red)
      .frame(maxWidth: .infinity, alignment: .leading)
  }
}
