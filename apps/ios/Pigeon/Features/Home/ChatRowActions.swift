import SwiftUI

/// Swipe actions and the context menu every chat row shares: read state and
/// pin on the leading edge, archive and delete on the trailing edge.
struct ChatRowActions: ViewModifier {
  @Environment(SessionManager.self) private var session
  let conversation: ConversationID
  let deleteTitle: String
  let onDelete: () -> Void

  private var unread: Bool { session.unreadCount(conversation) > 0 }
  private var pinned: Bool { session.isPinned(conversation) }
  private var archived: Bool { session.isArchived(conversation) }

  func body(content: Content) -> some View {
    content
      .swipeActions(edge: .leading) {
        readButton.tint(.blue)
        pinButton.tint(.orange)
      }
      .swipeActions(edge: .trailing) {
        Button(role: .destructive, action: onDelete) {
          Label(deleteTitle, systemImage: "trash")
        }
        archiveButton.tint(.gray)
      }
      .contextMenu {
        readButton
        pinButton
        MuteMenu(conversation: conversation)
        archiveButton
        Button(role: .destructive, action: onDelete) {
          Label(deleteTitle, systemImage: "trash")
        }
      }
  }

  private var readButton: some View {
    Button {
      if unread { session.markRead(conversation) } else { session.markUnread(conversation) }
    } label: {
      Label(
        unread ? "Mark as Read" : "Mark as Unread",
        systemImage: unread ? "envelope.open" : "envelope.badge")
    }
  }

  private var pinButton: some View {
    Button {
      session.setPinned(!pinned, conversation)
    } label: {
      Label(pinned ? "Unpin" : "Pin", systemImage: pinned ? "pin.slash" : "pin")
    }
  }

  private var archiveButton: some View {
    Button {
      session.setArchived(!archived, conversation)
    } label: {
      Label(
        archived ? "Unarchive" : "Archive",
        systemImage: archived ? "tray.and.arrow.up" : "archivebox")
    }
  }
}

/// Asks before deleting a 1:1 chat or clearing a group's history. Neither
/// touches the other side's copy.
struct ChatDeletionConfirmation: ViewModifier {
  @Environment(SessionManager.self) private var session
  @Binding var pending: ConversationID?

  private var isGroup: Bool {
    if case .group = pending { return true }
    return false
  }

  func body(content: Content) -> some View {
    content.confirmationDialog(
      isGroup ? "Clear this group's history?" : "Delete this chat?",
      isPresented: Binding(get: { pending != nil }, set: { if !$0 { pending = nil } }),
      titleVisibility: .visible
    ) {
      Button(isGroup ? "Clear History" : "Delete Chat", role: .destructive) { confirm() }
      Button("Cancel", role: .cancel) {}
    } message: {
      Text(
        isGroup
          ? "Messages are removed from \(session.deletionReach). You stay in the group."
          : "Messages are removed from \(session.deletionReach). The contact stays in your "
            + "contacts.")
    }
  }

  private func confirm() {
    switch pending {
    case .direct(let id):
      if let contact = session.contacts.first(where: { $0.id == id }) {
        session.deleteConversation(with: contact)
      }
    case .group(let id):
      session.clearGroupHistory(id)
    case nil:
      break
    }
  }
}

extension View {
  func chatRowActions(
    _ conversation: ConversationID, deleteTitle: String, onDelete: @escaping () -> Void
  ) -> some View {
    modifier(
      ChatRowActions(conversation: conversation, deleteTitle: deleteTitle, onDelete: onDelete))
  }
}
