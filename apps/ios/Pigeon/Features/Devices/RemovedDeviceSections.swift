import PigeonClientSDK
import SwiftUI

/// What is left to do for the user after a device was removed.
struct RemovedDeviceSections: View {
  @Environment(SessionManager.self) private var session
  let removal: DeviceRemoval
  let syncsHistory: Bool

  @State private var groupToUpgrade: ChatGroup?
  @State private var newGroup: NewGroupDraft?
  @State private var revokeProblem: String?

  private func groups(_ ids: [Data]) -> [ChatGroup] {
    session.groups.filter { ids.contains($0.groupID) }
  }

  var body: some View {
    Section {
      Label("Removed", systemImage: "checkmark.circle.fill")
      if !removal.alsoRemoved.isEmpty {
        LabeledContent("Removed with it", value: removal.alsoRemoved.formatted())
      }
    } footer: {
      Text("Contacts stop writing to it as soon as their app hears of it.")
    }
    .groupUpgradeConfirmation($groupToUpgrade)
    .sheet(item: $newGroup) { CreateGroupView(draft: $0) }
    ownedGroupsSection
    otherGroupsSection
    invitesSection
    if !removal.notTold.isEmpty {
      Section {
        ForEach(removal.notTold, id: \.self) { Text($0) }
      } header: {
        Text("Tell these contacts yourself")
      } footer: {
        Text(
          "Their Pigeon is too old to follow the change and may go on writing to the removed "
            + "device. Tell them another way.")
      }
    }
    if syncsHistory {
      Section("iCloud") {
        Text(
          "Pigeon uses a new key for your history from here on. Remove the device from your "
            + "Apple Account in Settings too, or it can still get that key.")
      }
    }
  }

  @ViewBuilder
  private var ownedGroupsSection: some View {
    let owned = groups(removal.ownedGroups)
    if !owned.isEmpty {
      Section("Still reads these groups") {
        ProblemText(
          "It owns these older groups, and nobody can take it out of them. It reads what is "
            + "written there until a new group takes their place.")
        ForEach(owned, id: \.groupID, content: ownedGroupRow)
      }
    }
  }

  private func ownedGroupRow(_ group: ChatGroup) -> some View {
    VStack(alignment: .leading, spacing: 8) {
      Text(group.name)
      if group.isReplaced {
        Text("A new group took its place.").font(.footnote).foregroundStyle(.secondary)
      } else if group.isBeingReplaced {
        Text(
          GroupUpgradeText.waiting(
            for: session.waitedFor(group), limit: GroupUpgradeText.allNames)
            ?? "A new group is about to take its place."
        )
        .font(.footnote).foregroundStyle(.secondary)
      } else if group.canBeUpgraded {
        Button("Upgrade Without It") { groupToUpgrade = group }
          .buttonStyle(.bordered)
      } else {
        Button("Make a New Group") { newGroup = session.newGroupDraft(from: group, adding: nil) }
          .buttonStyle(.bordered)
      }
    }
  }

  @ViewBuilder
  private var otherGroupsSection: some View {
    let others = groups(removal.otherGroups)
    if !others.isEmpty {
      Section {
        ForEach(others, id: \.groupID) { Text($0.name) }
      } header: {
        Text("Still in these groups for now")
      } footer: {
        Text(
          "Until an admin takes it out, it can read them. An admin's Pigeon may do that by itself. "
            + "Ask one, to be sure.")
      }
    }
  }

  @ViewBuilder
  private var invitesSection: some View {
    let shared = groups(removal.sharedGroups)
    if !shared.isEmpty {
      Section {
        ForEach(shared, id: \.groupID, content: inviteRow)
        if let revokeProblem { ProblemText(revokeProblem) }
      } header: {
        Text("Revoke invite links")
      } footer: {
        Text(
          "Whoever has the device may have seen an invite link to these groups and can ask to join "
            + "with it. Revoke yours here and on your other devices, and ask the other admins to "
            + "revoke theirs.")
      }
    }
  }

  private func inviteRow(_ group: ChatGroup) -> some View {
    HStack {
      Text(group.name)
      Spacer()
      if !session.inviteLinks(to: group).isEmpty {
        Button("Revoke Link", role: .destructive) { revoke(group) }
          .buttonStyle(.borderless)
      }
    }
  }

  private func revoke(_ group: ChatGroup) {
    do {
      for link in session.inviteLinks(to: group) { try session.revokeGroupInvite(link) }
      revokeProblem = nil
    } catch {
      revokeProblem = "Pigeon could not revoke the link to \(group.name). Try again."
    }
  }
}
