import SwiftUI
import UIKit

/// Copies a message's text. The pasteboard stays on this device: Pigeon marks
/// it local only, so Universal Clipboard does not send it to other devices.
struct MessageCopyButton: View {
  let text: String
  var title = "Copy"

  var body: some View {
    Button {
      UIPasteboard.general.setItems(
        [[UIPasteboard.typeAutomatic: text]], options: [.localOnly: true])
    } label: {
      Label(title, systemImage: "doc.on.doc")
    }
  }
}
