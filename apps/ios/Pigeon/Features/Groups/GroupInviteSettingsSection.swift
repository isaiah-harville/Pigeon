import PigeonClientSDK
import SwiftUI

struct GroupInviteSettingsSection: View {
  @Environment(SessionManager.self) private var session
  let groupID: Data
  let group: ChatGroup

  @State private var inviteIsPublic = false
  @State private var selectedInviteLink: GroupInviteLink?
  @State private var showInvite = false
  @State private var errorMessage: String?

  @ViewBuilder
  var body: some View {
    if group.admins.contains(session.myID), !group.dissolved {
      Section("Invite link") {
        inviteControls
        pendingInviteRequests
        if let errorMessage {
          Text(errorMessage).foregroundStyle(.red)
        }
      }
      .sheet(isPresented: $showInvite) {
        if let selectedInviteLink {
          GroupInviteShareView(link: selectedInviteLink) {
            try session.revokeGroupInvite(selectedInviteLink)
          }
        }
      }
    }
  }

  @ViewBuilder
  private var inviteControls: some View {
    if let active = activeInvite {
      Label(
        active.metadata.publicMode ? "Public · automatic approval" : "Private · admin approval",
        systemImage: active.metadata.publicMode ? "person.3.fill" : "lock.fill")
      Button("Show Link") {
        selectedInviteLink = active
        showInvite = true
      }
      Text("Revoke this link before changing how people join.")
        .font(.footnote)
        .foregroundStyle(.secondary)
    } else if group.members.count < SessionManager.maximumGroupMembers {
      Toggle("Public · join automatically", isOn: $inviteIsPublic)
      Text(
        inviteIsPublic
          ? "Anyone holding the link can join while an admin is online."
          : "Each request needs an admin's approval."
      )
      .font(.footnote)
      .foregroundStyle(.secondary)
      Button("Create Link") { createInvite() }
    }
  }

  private var pendingInviteRequests: some View {
    ForEach(groupInvites, id: \.link) { invite in
      ForEach(invite.requests.filter { $0.progress == .pending }, id: \.requestId) { request in
        VStack(alignment: .leading, spacing: 8) {
          requesterSummary(request.memberId)
          HStack {
            Button("Approve") { decide(request, of: invite, approve: true) }
            Button("Reject", role: .destructive) { decide(request, of: invite, approve: false) }
          }
        }
      }
    }
  }

  private var groupInvites: [Invite] {
    session.groupInvites.filter { $0.groupId == groupID.hexEncoded }
  }

  private var activeInvite: GroupInviteLink? {
    groupInvites.compactMap { GroupInviteLink(scanned: $0.link) }.first
  }

  private func createInvite() {
    do {
      let link = try session.createGroupInvite(
        groupID: groupID, publicMode: inviteIsPublic,
        expiresAt: Date().addingTimeInterval(7 * 24 * 60 * 60))
      selectedInviteLink = link
      showInvite = true
    } catch {
      errorMessage = "Could not create the invite. Check relay and storage, then try again."
    }
  }

  private func decide(_ request: JoinRequest, of invite: Invite, approve: Bool) {
    do {
      try session.decideGroupInviteRequest(request, of: invite, approve: approve)
    } catch {
      errorMessage = "Could not save the decision. Check storage and try again."
    }
  }

  @ViewBuilder
  private func requesterSummary(_ memberID: String) -> some View {
    let requester = session.joinRequester(memberID)
    if let contact = requester.contact {
      HStack(spacing: 5) {
        Text(contact.displayName)
        VerifiedBadge(verified: contact.verifiedInPerson)
      }
    } else {
      Text("Unknown requester · verify identity before approving")
    }
    VStack(alignment: .leading, spacing: 2) {
      Text("Safety number")
      Text(requester.safetyNumber)
        .monospaced()
        .textSelection(.enabled)
    }
    .font(.caption)
    .foregroundStyle(.secondary)
    .accessibilityElement(children: .combine)
  }
}
