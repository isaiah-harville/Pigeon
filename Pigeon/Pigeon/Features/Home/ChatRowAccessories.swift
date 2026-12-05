import SwiftUI

/// The muted bell and unread count a chat row shows on its trailing edge.
struct ChatRowBadges: View {
  @Environment(SessionManager.self) private var session
  let conversation: ConversationID

  var body: some View {
    let unread = session.unreadCount(conversation)
    let muted = session.isMuted(conversation)
    HStack(spacing: 6) {
      if muted {
        Image(systemName: "bell.slash.fill")
          .font(.caption)
          .foregroundStyle(.secondary)
      }
      if unread > 0 {
        Text(unread > 99 ? "99+" : "\(unread)")
          .font(.caption.weight(.semibold).monospacedDigit())
          .foregroundStyle(.white)
          .padding(.horizontal, 7)
          .padding(.vertical, 2)
          .frame(minWidth: 22)
          .background(Capsule().fill(muted ? Color.secondary : Color.accentColor))
      }
    }
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(Self.accessibilityLabel(unread: unread, muted: muted))
  }

  static func accessibilityLabel(unread: Int, muted: Bool) -> String {
    var parts: [String] = []
    if unread > 0 { parts.append(unread == 1 ? "1 unread message" : "\(unread) unread messages") }
    if muted { parts.append("Muted") }
    return parts.joined(separator: ", ")
  }
}
