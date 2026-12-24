import SwiftUI

/// Everyone in a group, with the devices each of them has in it.
struct GroupMembersSection: View {
  @Environment(SessionManager.self) private var session
  let group: ChatGroup
  let onAdd: () -> Void
  let onChange: (GroupAction) -> Void
  @Binding var memberToBlock: GroupMember?

  var body: some View {
    Section {
      if group.admins.contains(session.myID), !group.isReplaced,
        group.members.count < SessionManager.maximumGroupMembers
      {
        Button(action: onAdd) {
          Label("Add Member", systemImage: "person.badge.plus")
        }
      }
      ForEach(group.roster) { member in
        GroupMemberRow(
          member: member,
          actions: group.actions(
            on: member, by: session.myID, smallest: session.smallestGroup(group)),
          onChange: onChange
        ) { memberToBlock = member }
      }
    } header: {
      Text("Members")
    } footer: {
      if group.people.contains(where: { !$0.isConfirmed }) {
        Text(
          "\u{201C}Not confirmed\u{201D} means that only an admin has said that these devices "
            + "belong to the same person. None of the devices has said so.")
      }
    }
  }
}

private struct GroupMemberRow: View {
  @Environment(SessionManager.self) private var session
  let member: GroupMember
  let actions: [GroupMemberAction]
  let onChange: (GroupAction) -> Void
  let onBlock: () -> Void

  private var role: String? {
    switch member.role {
    case .owner: "Owner"
    case .admin: "Admin"
    case .member: nil
    }
  }

  private var joining: String {
    let count = member.expectedDevices
    return count == 1 ? "1 more device is joining" : "\(count) more devices are joining"
  }

  var body: some View {
    let name = session.name(of: member)
    HStack(spacing: 12) {
      Avatar(mark: .initials(name), seed: member.devices.first ?? member.id, size: 40)
      VStack(alignment: .leading, spacing: 2) {
        Text(name)
        if let role {
          Text(role).font(.caption).foregroundStyle(.secondary)
        }
        ForEach(session.listedDevices(of: member), content: deviceLine)
        if member.expectedDevices > 0 {
          Text(joining)
            .font(.caption).foregroundStyle(.secondary)
        }
        GroupMemberBlockedCaption(member: member)
      }
      Spacer()
      if !session.isMine(member), !member.devices.isEmpty {
        menu(name)
      }
    }
  }

  private func deviceLine(_ device: GroupMemberDevice) -> some View {
    HStack(alignment: .firstTextBaseline, spacing: 4) {
      Text(device.name).foregroundStyle(.secondary)
      if !member.isConfirmed {
        Text("· Not confirmed").foregroundStyle(.orange)
      }
    }
    .font(.caption)
    .accessibilityElement(children: .combine)
  }

  private func menu(_ name: String) -> some View {
    Menu {
      ForEach(actions, id: \.self, content: button)
      GroupMemberBlockButton(member: member, onBlock: onBlock)
    } label: {
      Image(systemName: "ellipsis.circle")
    }
    .accessibilityLabel("Actions for \(name)")
  }

  @ViewBuilder
  private func button(_ action: GroupMemberAction) -> some View {
    if let device = member.devices.first {
      switch action {
      case .promote: Button("Make Admin") { onChange(.promote(device)) }
      case .demote: Button("Remove as Admin") { onChange(.demote(device)) }
      case .remove:
        Button("Remove from Group", role: .destructive) { onChange(.remove(device)) }
      }
    }
  }
}
