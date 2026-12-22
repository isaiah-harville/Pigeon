import PigeonFFI
import SwiftUI

/// Picks the chat for a link or text shared from another app. Picking only
/// chooses where the draft goes; nothing is sent until the user sends it.
struct SendSharedLinkView: View {
  @Environment(SessionManager.self) private var session
  @Environment(\.dismiss) private var dismiss

  let link: SharedLink
  let onPick: (Data) -> Void

  private enum Target: Identifiable {
    case contact(Contact)
    case group(PigeonGroupState)

    var id: Data {
      switch self {
      case .contact(let contact): contact.id
      case .group(let group): group.groupID
      }
    }
  }

  private typealias Candidate = (target: Target, latest: Date?, name: String)

  /// Most recent conversation first, then chats with no messages by name.
  private var targets: [Target] {
    let contacts: [Candidate] = session.contacts.filter { $0.requestState != .incoming }
      .map { (.contact($0), session.lastMessage(with: $0)?.date, $0.displayName) }
    let groups: [Candidate] = session.groups.filter { !$0.dissolved }
      .map { (.group($0), session.groupConversations[$0.groupID]?.messages.last?.date, $0.name) }
    return (contacts + groups).sorted { lhs, rhs in
      switch (lhs.latest, rhs.latest) {
      case (let left?, let right?): return left > right
      case (.some, nil): return true
      case (nil, .some): return false
      case (nil, nil):
        return lhs.name.localizedCaseInsensitiveCompare(rhs.name) == .orderedAscending
      }
    }.map(\.target)
  }

  var body: some View {
    NavigationStack {
      List {
        Section { SharedLinkSummary(link: link) }
        if targets.isEmpty {
          ContentUnavailableView(
            "No chats yet", systemImage: "bubble.left",
            description: Text("Add a contact or join a group, then share again."))
        } else {
          chatsSection
        }
      }
      .navigationTitle("Send to")
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .cancellationAction) {
          Button("Cancel") { dismiss() }
        }
      }
    }
  }

  private var chatsSection: some View {
    Section("Chats") {
      ForEach(targets) { target in
        Button {
          onPick(target.id)
        } label: {
          row(target)
        }
        .tint(.primary)
        .listRowInsets(EdgeInsets(top: 8, leading: 16, bottom: 8, trailing: 16))
      }
    }
  }

  @ViewBuilder
  private func row(_ target: Target) -> some View {
    switch target {
    case .contact(let contact): ContactRow(contact: contact)
    case .group(let group): GroupRow(group: group)
    }
  }
}
