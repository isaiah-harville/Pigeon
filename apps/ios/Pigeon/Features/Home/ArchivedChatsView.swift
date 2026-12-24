import PigeonClientSDK
import SwiftUI

/// The last row of the chat list, shown while any chat is archived.
struct ArchivedChatsRow: View {
  @Environment(SessionManager.self) private var session

  private var count: Int {
    session.archivedGroups.count + session.archivedChatContacts.count
  }

  var body: some View {
    if !session.archivedGroups.isEmpty || !session.archivedChatContacts.isEmpty {
      Section {
        NavigationLink {
          ArchivedChatsView()
        } label: {
          LabeledContent {
            Text("\(count)").monospacedDigit()
          } label: {
            Label("Archived", systemImage: "archivebox")
          }
        }
      }
    }
  }
}

/// Chats moved out of the main list. A new message brings a chat back unless
/// it is muted.
struct ArchivedChatsView: View {
  @Environment(SessionManager.self) private var session
  @State private var pendingDeletion: ConversationID?

  var body: some View {
    Group {
      if session.archivedGroups.isEmpty && session.archivedChatContacts.isEmpty {
        ContentUnavailableView(
          "No Archived Chats", systemImage: "archivebox",
          description: Text("Swipe left on a chat to archive it."))
      } else {
        archivedList
      }
    }
    .modifier(ChatDeletionConfirmation(pending: $pendingDeletion))
    .navigationTitle("Archived")
    .navigationBarTitleDisplayMode(.inline)
  }

  private var archivedList: some View {
    List {
      ForEach(session.archivedGroups, id: \.groupID) { group in
        NavigationLink {
          GroupChatView(groupID: group.groupID)
        } label: {
          GroupRow(group: group)
        }
        .chatRowActions(.group(group.groupID), deleteTitle: "Clear History") {
          pendingDeletion = .group(group.groupID)
        }
      }
      ForEach(session.archivedChatContacts, id: \.firstDevice) { contact in
        NavigationLink {
          ChatView(contact: contact)
        } label: {
          ContactRow(contact: contact)
        }
        .chatRowActions(.direct(contact.id), deleteTitle: "Delete Chat") {
          pendingDeletion = .direct(contact.id)
        }
      }
    }
    .listStyle(.plain)
  }
}
