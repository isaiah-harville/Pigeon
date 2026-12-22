import SwiftUI

/// The pin, muted bell, and unread count a chat row shows on its trailing edge.
struct ChatRowBadges: View {
  @Environment(SessionManager.self) private var session
  let conversation: ConversationID

  var body: some View {
    let unread = session.unreadCount(conversation)
    let muted = session.isMuted(conversation)
    let pinned = session.isPinned(conversation)
    HStack(spacing: 6) {
      if pinned {
        Image(systemName: "pin.fill")
          .font(.caption)
          .foregroundStyle(.secondary)
      }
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
    .accessibilityLabel(Self.accessibilityLabel(unread: unread, muted: muted, pinned: pinned))
  }

  static func accessibilityLabel(unread: Int, muted: Bool, pinned: Bool) -> String {
    var parts: [String] = []
    if pinned { parts.append("Pinned") }
    if unread > 0 { parts.append(unread == 1 ? "1 unread message" : "\(unread) unread messages") }
    if muted { parts.append("Muted") }
    return parts.joined(separator: ", ")
  }
}
