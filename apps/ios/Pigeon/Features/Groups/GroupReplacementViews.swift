import SwiftUI

/// Takes the composer's place in a group that another one replaced.
struct ReplacedGroupFooter: View {
  @Environment(SessionManager.self) private var session
  let group: ChatGroup
  let onOpen: (Data) -> Void

  var body: some View {
    VStack(spacing: 10) {
      Text(GroupUpgradeText.replaced(hasNewGroup: session.hasGroup(group.newGroup)))
        .font(.footnote)
        .foregroundStyle(.secondary)
        .multilineTextAlignment(.center)
        .fixedSize(horizontal: false, vertical: true)
      GroupLeftOutNote(group: group, limit: GroupUpgradeText.namesInChat)
        .fixedSize(horizontal: false, vertical: true)
      if let new = group.newGroup, session.hasGroup(new) {
        Button {
          onOpen(new)
        } label: {
          Text("Open New Group").frame(maxWidth: .infinity)
        }
        .buttonStyle(.borderedProminent)
      }
    }
    .frame(maxWidth: .infinity)
    .padding()
    .background(.bar)
  }
}

/// Stands above the first message of a group that replaced another one.
struct EarlierGroupCard: View {
  @Environment(SessionManager.self) private var session
  let group: ChatGroup
  let onOpen: (Data) -> Void

  var body: some View {
    if let old = group.replacedGroup, session.hasGroup(old) {
      VStack(spacing: 10) {
        Text(
          "This group took the place of an older one. Check who is in it before you go on. Old "
            + "messages stay in the old group."
        )
        .font(.footnote)
        .foregroundStyle(.secondary)
        .multilineTextAlignment(.center)
        GroupLeftOutNote(group: group, limit: GroupUpgradeText.namesInChat)
        Button("Open Old Group") { onOpen(old) }
          .buttonStyle(.bordered)
      }
      .frame(maxWidth: .infinity)
      .padding()
      .background(.fill.quaternary, in: RoundedRectangle(cornerRadius: 16))
    }
  }
}

/// Says in every member's chat that the group is about to be replaced.
struct GroupBeingReplacedBanner: View {
  @Environment(SessionManager.self) private var session
  let group: ChatGroup
  let onTap: () -> Void

  var body: some View {
    if group.isBeingReplaced {
      Button(action: onTap) {
        VStack(alignment: .leading, spacing: 4) {
          Label(
            session.replacementNote(for: group),
            systemImage: "arrow.trianglehead.2.clockwise.rotate.90"
          )
          .font(.callout.weight(.semibold))
          if let note = GroupUpgradeText.waiting(
            for: session.waitedFor(group), limit: GroupUpgradeText.namesInChat)
          {
            Text(note).font(.footnote).foregroundStyle(.secondary)
          }
        }
        .multilineTextAlignment(.leading)
        .fixedSize(horizontal: false, vertical: true)
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.accentColor.opacity(0.1))
      }
      .buttonStyle(.plain)
      .accessibilityHint("Opens the group's settings")
    }
  }
}
