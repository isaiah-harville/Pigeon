import SwiftUI

/// What happened in a group, between its messages.
struct GroupStatusLine: View {
  @Environment(SessionManager.self) private var session
  let status: GroupStatusEvent
  let group: ChatGroup?

  var body: some View {
    let text = session.groupStatusText(status)
    if let group, group.isActive(for: session.myID),
      let invitee = status.inviteeWithOldApp(notIn: group)
    {
      InviteeNotAddedNotice(group: group, invitee: invitee, text: text)
    } else {
      ChatTimelineMarker(text: text)
    }
  }
}

/// Says in a group's chat that someone could not be added because their app is
/// too old for it, and offers a new group with them.
private struct InviteeNotAddedNotice: View {
  @Environment(SessionManager.self) private var session
  let group: ChatGroup
  let invitee: Data
  let text: String

  @State private var newGroup: NewGroupDraft?

  var body: some View {
    VStack(spacing: 10) {
      Text(
        "\(text) They can join once they have updated it. Until then, you can make a new group "
          + "with everyone here and \(session.groupMemberName(invitee))."
      )
      .font(.footnote)
      .foregroundStyle(.secondary)
      .multilineTextAlignment(.center)
      Button("Make a New Group") {
        newGroup = session.newGroupDraft(from: group, adding: invitee)
      }
      .buttonStyle(.bordered)
    }
    .frame(maxWidth: .infinity)
    .padding()
    .background(.fill.quaternary, in: RoundedRectangle(cornerRadius: 16))
    .sheet(item: $newGroup) { CreateGroupView(draft: $0) }
  }
}
