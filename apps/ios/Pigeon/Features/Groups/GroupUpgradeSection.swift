import SwiftUI

/// Where a group's settings offer to replace it, and say how that goes.
struct GroupUpgradeSection: View {
  @Environment(SessionManager.self) private var session
  let group: ChatGroup

  @State private var groupToUpgrade: ChatGroup?
  @State private var problem: String?

  @ViewBuilder
  var body: some View {
    if group.canBeUpgraded {
      offer
    } else if group.isBeingReplaced {
      progress
    } else if group.isReplaced {
      Section("Replaced") {
        Text(GroupUpgradeText.replaced(hasNewGroup: session.hasGroup(group.newGroup)))
        GroupLeftOutNote(group: group)
      }
    } else if session.hasGroup(group.replacedGroup) {
      Section("Older group") {
        Text("This group took the place of an older one, which keeps its messages.")
        GroupLeftOutNote(group: group)
      }
    }
  }

  private var offer: some View {
    Section {
      Button {
        groupToUpgrade = group
      } label: {
        Label("Upgrade Group", systemImage: "arrow.up.circle")
      }
      .groupUpgradeConfirmation($groupToUpgrade)
      waitingNote
    } header: {
      Text("Upgrade")
    } footer: {
      Text(
        "This is an older group. In a new one each person is one member, their new devices join "
          + "by themselves, and a lost device can be taken out even if it owns the group.")
    }
  }

  private var progress: some View {
    Section("Upgrade") {
      Label {
        Text(session.replacementNote(for: group))
      } icon: {
        ProgressView()
      }
      waitingNote
      if !session.waitedFor(group).isEmpty {
        Text("To go on without someone, remove them from the group.")
          .font(.footnote).foregroundStyle(.secondary)
      }
      if group.upgrade?.canCancel == true {
        Button("Cancel Upgrade", role: .destructive, action: cancel)
      }
      if let problem { ProblemText(problem) }
    }
  }

  @ViewBuilder
  private var waitingNote: some View {
    if let note = GroupUpgradeText.waiting(
      for: session.waitedFor(group), limit: GroupUpgradeText.allNames)
    {
      Text(note).font(.footnote).foregroundStyle(.secondary)
    }
  }

  private func cancel() {
    do {
      try session.cancelGroupUpgrade(group)
      problem = nil
    } catch {
      problem = "Pigeon could not cancel the upgrade. The new group may be there already."
    }
  }
}

/// Names whoever is in the old group and not in the new one.
struct GroupLeftOutNote: View {
  @Environment(SessionManager.self) private var session
  let group: ChatGroup
  var limit = GroupUpgradeText.allNames

  var body: some View {
    let left = session.leftOut(of: group)
    if let text = GroupUpgradeText.leftOut(
      people: left.people.map(session.groupMemberName),
      devices: left.devices.map(session.shownDevice), limit: limit)
    {
      ProblemText(text)
    }
  }
}

extension View {
  /// Asks before the group in `group` is replaced, and starts it.
  func groupUpgradeConfirmation(_ group: Binding<ChatGroup?>) -> some View {
    modifier(GroupUpgradeConfirmation(group: group))
  }
}

private struct GroupUpgradeConfirmation: ViewModifier {
  @Environment(SessionManager.self) private var session
  @Binding var group: ChatGroup?
  @State private var problem: String?

  func body(content: Content) -> some View {
    content
      .alert(
        "Upgrade “\(group?.name ?? "")”?",
        isPresented: Binding(get: { group != nil }, set: { if !$0 { group = nil } }),
        presenting: group
      ) { group in
        Button("Upgrade") { Task { await upgrade(group) } }
        Button("Cancel", role: .cancel) {}
      } message: { group in
        Text(GroupUpgradeText.question(waitingFor: session.waitedFor(group)))
      }
      .alert(
        "Group Not Upgraded",
        isPresented: Binding(get: { problem != nil }, set: { if !$0 { problem = nil } })
      ) {
        Button("OK", role: .cancel) {}
      } message: {
        Text(problem ?? "")
      }
  }

  private func upgrade(_ group: ChatGroup) async {
    do {
      try await session.upgradeGroup(group)
    } catch {
      problem =
        "Check that you are online and that no other change to the group is waiting, then try "
        + "again. Nothing changed."
    }
  }
}
