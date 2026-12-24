import PigeonClientSDK
import SwiftUI

struct GroupSettingsView: View {
  @Environment(SessionManager.self) private var session
  @Environment(\.dismiss) private var dismiss
  let groupID: Data

  @State private var showRename = false
  @State private var proposedName = ""
  @State private var showAddMember = false
  @State private var showRecovery = false
  @State private var showRelayChange = false
  @State private var confirmation: DestructiveAction?
  @State private var errorMessage: String?
  @State private var proposedRelayURL = ""
  @State private var recoveryInProgress = false
  @State private var relayChangeInProgress = false
  @State private var recoveryStatusMessage: String?
  @State private var memberToBlock: Data?

  private enum DestructiveAction: String, Identifiable {
    case leave
    case dissolve
    var id: String { rawValue }
  }

  private var group: ChatGroup? { session.groups.first { $0.groupID == groupID } }

  var body: some View {
    NavigationStack {
      settingsContent
        .navigationTitle("Group Info")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
          ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
        }
    }
    .alert("Change Group Name", isPresented: $showRename) {
      TextField("Group name", text: $proposedName)
      Button("Cancel", role: .cancel) {}
      Button("Save") { apply(.rename(proposedName)) }
    }
    .alert("Recover Group Relay", isPresented: $showRecovery) {
      TextField("https://relay.example", text: $proposedRelayURL)
        .textInputAutocapitalization(.never)
        .keyboardType(.URL)
      Button("Cancel", role: .cancel) {}
      Button("Start Recovery") { startRecovery() }
        .disabled(recoveryInProgress || replacementRelayURL == nil)
    } message: {
      Text(
        "Admins will authenticate this replacement inside the existing MLS group. "
          + "The relay changes only after the required admin quorum agrees."
      )
    }
    .alert("Change Group Relay", isPresented: $showRelayChange) {
      TextField("https://relay.example", text: $proposedRelayURL)
        .textInputAutocapitalization(.never)
        .keyboardType(.URL)
      Button("Cancel", role: .cancel) {}
      Button("Change") { changeRelay() }
        .disabled(relayChangeInProgress || replacementRelayURL == nil)
    } message: {
      Text(
        "The new endpoint must use the group's current coordinator key. "
          + "Use relay recovery when moving to a different operator."
      )
    }
    .confirmationDialog(
      confirmation == .dissolve ? "Dissolve this group?" : "Leave this group?",
      isPresented: confirmationBinding,
      titleVisibility: .visible
    ) {
      if confirmation == .dissolve {
        Button("Dissolve Group", role: .destructive) { apply(.dissolve) }
      } else {
        Button("Leave Group", role: .destructive) { apply(.leave) }
      }
      Button("Cancel", role: .cancel) {}
    } message: {
      Text(
        confirmation == .dissolve
          ? "Dissolving is permanent for every member."
          : leaveWarning)
    }
    .sheet(isPresented: $showAddMember) { AddGroupMemberView(groupID: groupID) }
    .modifier(GroupMemberBlockConfirmation(member: $memberToBlock))
  }
}

extension GroupSettingsView {
  @ViewBuilder
  private var settingsContent: some View {
    if let group {
      Form {
        groupHeader(group)
        ownerControls(group)
        recoveryControls(group)
        MuteSettingsSection(conversation: .group(group.groupID))
        ReadReceiptsSection(conversation: .group(group.groupID))
        membersSection(group)
        GroupInviteSettingsSection(groupID: groupID, group: group)
        securitySection
        destructiveSection(group)
        errorSection
      }
    } else {
      ContentUnavailableView("Group unavailable", systemImage: "person.3.sequence")
    }
  }

  @ViewBuilder
  private func recoveryControls(_ group: ChatGroup) -> some View {
    if isAdmin(group), !group.dissolved {
      Section("Relay recovery") {
        Button {
          proposedRelayURL = group.relayURL
          showRecovery = true
        } label: {
          Label("Recover Group Relay", systemImage: "arrow.trianglehead.2.clockwise.rotate.90")
        }
        .disabled(recoveryInProgress)
        if recoveryInProgress {
          HStack {
            ProgressView()
            Text("Starting authenticated recovery…")
          }
        } else if let recoveryStatusMessage {
          Text(recoveryStatusMessage)
            .font(.footnote)
            .foregroundStyle(.secondary)
        }
      }
    }
  }

  private func groupHeader(_ group: ChatGroup) -> some View {
    Section {
      HStack(spacing: 16) {
        Avatar(mark: .group, seed: group.groupID, size: 64)
        VStack(alignment: .leading, spacing: 3) {
          Text(group.name).font(.title3.weight(.semibold))
          Text("\(session.peopleCount(group.members)) members · MLS epoch \(group.epoch)")
            .font(.footnote).foregroundStyle(.secondary)
          if !group.pendingInvitees.isEmpty {
            Text("Adding \(group.pendingInvitees.count) more…")
              .font(.footnote).foregroundStyle(.secondary)
          }
        }
      }
    }
  }

  @ViewBuilder
  private func ownerControls(_ group: ChatGroup) -> some View {
    if isOwner(group) {
      Section("Owner controls") {
        renameButton(group)
        relayButton(group)
        LabeledContent("Current relay", value: URL(string: group.relayURL)?.host ?? group.relayURL)
        if relayChangeInProgress {
          HStack {
            ProgressView()
            Text("Verifying coordinator and staging relay change…")
          }
          .font(.footnote)
          .foregroundStyle(.secondary)
        }
      }
    }
  }

  private func renameButton(_ group: ChatGroup) -> some View {
    Button {
      proposedName = group.name
      showRename = true
    } label: {
      Label("Change Group Name", systemImage: "pencil")
    }
  }

  private func relayButton(_ group: ChatGroup) -> some View {
    Button {
      proposedRelayURL = group.relayURL
      showRelayChange = true
    } label: {
      Label("Change Group Relay", systemImage: "network")
    }
    .disabled(relayChangeInProgress)
  }

  private func membersSection(_ group: ChatGroup) -> some View {
    Section("Members") {
      if isAdmin(group), group.members.count < SessionManager.maximumGroupMembers {
        Button {
          showAddMember = true
        } label: {
          Label("Add Member", systemImage: "person.badge.plus")
        }
      }
      ForEach(group.members, id: \.self) { identity in
        memberRow(identity, group: group)
      }
    }
  }

  private var securitySection: some View {
    Section("Security") {
      Label("End-to-end encrypted with MLS", systemImage: "lock.shield.fill")
      Text(
        "New members can decrypt only messages sent after they join. Membership "
          + "and policy changes are authenticated and serialized by the selected relay."
      )
      .font(.footnote)
      .foregroundStyle(.secondary)
    }
  }

  @ViewBuilder
  private func destructiveSection(_ group: ChatGroup) -> some View {
    if group.dissolved {
      Section {
        Label("Group dissolved", systemImage: "exclamationmark.lock.fill")
          .foregroundStyle(.red)
      }
    } else if isOwner(group) {
      Section {
        Button("Dissolve Group", role: .destructive) { confirmation = .dissolve }
      }
    } else if group.members.contains(session.myID), group.members.count > 3 {
      Section {
        if group.isLeaving {
          HStack {
            ProgressView()
            Text("Waiting for an admin to approve your leave request…")
          }
          .font(.footnote)
          .foregroundStyle(.secondary)
        } else {
          Button("Leave Group", role: .destructive) { confirmation = .leave }
        }
      }
    }
  }

  @ViewBuilder
  private var errorSection: some View {
    if let errorMessage {
      Section { Text(errorMessage).foregroundStyle(.red) }
    }
  }

  @ViewBuilder
  private func memberRow(_ identity: Data, group: ChatGroup) -> some View {
    let owner = identity == group.owner
    let admin = group.admins.contains(identity)
    HStack(spacing: 12) {
      Avatar(mark: .initials(session.groupMemberName(identity)), seed: identity, size: 40)
      VStack(alignment: .leading, spacing: 2) {
        Text(session.groupMemberName(identity))
        if owner {
          Text("Owner").font(.caption).foregroundStyle(.secondary)
        } else if admin {
          Text("Admin").font(.caption).foregroundStyle(.secondary)
        }
        if let device = session.deviceName(of: identity) {
          Text(device).font(.caption).foregroundStyle(.secondary)
        }
        GroupMemberBlockedCaption(member: identity)
      }
      Spacer()
      if !session.isMine(identity) {
        memberMenu(identity, admin: admin, group: group)
      }
    }
  }

  private func memberMenu(_ identity: Data, admin: Bool, group: ChatGroup) -> some View {
    Menu {
      if canManage(identity, in: group) {
        if admin {
          Button("Remove as Admin") { apply(.demote(identity)) }
        } else {
          Button("Make Admin") { apply(.promote(identity)) }
        }
        if group.members.count > 3 {
          Button("Remove from Group", role: .destructive) {
            apply(.remove(identity))
          }
        }
      }
      GroupMemberBlockButton(member: identity) { memberToBlock = identity }
    } label: {
      Image(systemName: "ellipsis.circle")
    }
    .accessibilityLabel("Actions for \(session.groupMemberName(identity))")
  }

  private var leaveWarning: String {
    let others = session.otherOwnDevices.filter { group?.members.contains($0.id) == true }
    let warning = "You will lose access to messages sent after you leave."
    return others.isEmpty
      ? warning : warning + " Your other devices stay in the group until you leave on each one."
  }

  private func isOwner(_ group: ChatGroup) -> Bool { group.owner == session.myID }

  private func isAdmin(_ grp: ChatGroup) -> Bool {
    grp.admins.contains(session.myID)
  }

  private func canManage(_ identity: Data, in group: ChatGroup) -> Bool {
    isAdmin(group) && identity != session.myID
      && identity != group.owner && !group.dissolved
  }

  private var confirmationBinding: Binding<Bool> {
    Binding(get: { confirmation != nil }, set: { if !$0 { confirmation = nil } })
  }

  private var replacementRelayURL: URL? {
    guard let url = URL(string: proposedRelayURL.trimmingCharacters(in: .whitespacesAndNewlines)),
      RelayURL.isGroupRelay(url)
    else { return nil }
    return url
  }

  private func startRecovery() {
    guard let group, let replacementRelayURL else { return }
    recoveryInProgress = true
    recoveryStatusMessage = nil
    Task {
      do {
        try await session.recoverGroup(group, using: replacementRelayURL)
        recoveryStatusMessage =
          "Recovery proposed. Pigeon will switch relays after the required admin quorum agrees."
      } catch {
        errorMessage =
          "Recovery was not staged. Verify the replacement relay and try again."
      }
      recoveryInProgress = false
    }
  }

  private func changeRelay() {
    guard let group, let replacementRelayURL else { return }
    relayChangeInProgress = true
    errorMessage = nil
    Task {
      do {
        try await session.changeGroupRelay(group, to: replacementRelayURL)
      } catch SessionManager.GroupRecoveryError.coordinatorMismatch {
        errorMessage =
          "That relay uses a different coordinator key. Use Recover Group Relay instead."
      } catch {
        errorMessage = "The relay change could not be staged. Verify the relay and try again."
      }
      relayChangeInProgress = false
    }
  }

  private func apply(_ action: GroupAction) {
    guard let group else { return }
    do {
      try session.changeGroup(group, action)
      confirmation = nil
    } catch {
      errorMessage = "Could not save the change. Check your role and pending group changes."
    }
  }
}
