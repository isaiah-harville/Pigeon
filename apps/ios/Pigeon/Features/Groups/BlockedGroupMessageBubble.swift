import SwiftUI

/// A group message from a blocked member, collapsed until tapped.
struct BlockedGroupMessageBubble: View {
  let onReveal: () -> Void

  var body: some View {
    HStack {
      Button(action: onReveal) {
        HStack(spacing: 6) {
          Label(SessionManager.blockedGroupMessagePlaceholder, systemImage: "hand.raised")
            .font(.callout.italic())
          Text("Show").font(.callout.weight(.semibold))
        }
        .foregroundStyle(.secondary)
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .overlay(Capsule().strokeBorder(.quaternary))
        .contentShape(Capsule())
      }
      .buttonStyle(.plain)
      .accessibilityHint("Shows the message")
      Spacer(minLength: 48)
    }
  }
}
