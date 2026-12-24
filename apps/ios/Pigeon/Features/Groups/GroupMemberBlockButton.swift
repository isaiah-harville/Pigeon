import SwiftUI

/// Block or Unblock for one group member's menu. Blocking asks first through
/// `onBlock`; unblocking acts at once.
struct GroupMemberBlockButton: View {
  @Environment(SessionManager.self) private var session
  let member: GroupMember
  let onBlock: () -> Void

  var body: some View {
    if session.isBlocked(member) {
      Button {
        session.unblockGroupMember(member)
      } label: {
        Label("Unblock", systemImage: "hand.raised.slash")
      }
    } else {
      Button(role: .destructive, action: onBlock) {
        Label("Block", systemImage: "hand.raised")
      }
    }
  }
}

struct GroupMemberBlockedCaption: View {
  @Environment(SessionManager.self) private var session
  let member: GroupMember

  var body: some View {
    if session.isBlocked(member) {
      Text("\(Image(systemName: "hand.raised.fill")) Blocked")
        .font(.caption)
        .foregroundStyle(.red)
    }
  }
}

/// Asks before blocking the group member in `member`, then clears it.
struct GroupMemberBlockConfirmation: ViewModifier {
  @Environment(SessionManager.self) private var session
  @Binding var member: GroupMember?

  func body(content: Content) -> some View {
    content.blockConfirmation(
      name: member.map(session.name(of:)) ?? "",
      deletesFrom: session.deletionReach,
      isPresented: Binding(get: { member != nil }, set: { if !$0 { member = nil } })
    ) {
      if let member { session.blockGroupMember(member) }
    }
  }
}
