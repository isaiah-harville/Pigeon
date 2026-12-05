import SwiftUI

/// Block or Unblock for one group member's menu. Blocking asks first through
/// `onBlock`; unblocking acts at once.
struct GroupMemberBlockButton: View {
  @Environment(SessionManager.self) private var session
  let rootIdentity: Data
  let onBlock: () -> Void

  var body: some View {
    if let memberID = session.memberID(forRoot: rootIdentity) {
      if session.isBlocked(memberID: memberID) {
        Button {
          session.unblockContact(id: memberID)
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
}

struct GroupMemberBlockedCaption: View {
  @Environment(SessionManager.self) private var session
  let rootIdentity: Data

  var body: some View {
    if session.memberID(forRoot: rootIdentity).map(session.isBlocked(memberID:)) == true {
      Text("\(Image(systemName: "hand.raised.fill")) Blocked")
        .font(.caption)
        .foregroundStyle(.red)
    }
  }
}

/// Asks before blocking the group member in `member`, then clears it.
struct GroupMemberBlockConfirmation: ViewModifier {
  @Environment(SessionManager.self) private var session
  @Binding var member: Data?

  func body(content: Content) -> some View {
    content.blockConfirmation(
      name: member.map(session.groupMemberName) ?? "",
      isPresented: Binding(get: { member != nil }, set: { if !$0 { member = nil } })
    ) {
      if let member { session.blockGroupMember(rootIdentity: member) }
    }
  }
}
