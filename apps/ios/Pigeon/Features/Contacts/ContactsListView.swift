import SwiftUI

struct ContactsListView: View {
  @Environment(SessionManager.self) private var session
  @Environment(\.dismiss) private var dismiss

  let onOpenChat: (Data) -> Void

  @State private var showAddContact = false
  @State private var contactToRemove: Contact?
  @State private var removalFailed = false
  @State private var pendingAddedChatID: Data?

  private var contacts: [Contact] {
    session.contacts.filter { $0.requestState != .incoming }.sorted { lhs, rhs in
      lhs.displayName.localizedCaseInsensitiveCompare(rhs.displayName) == .orderedAscending
    }
  }

  var body: some View {
    NavigationStack {
      content
        .navigationTitle("Contacts")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar { toolbarContent }
        .sheet(isPresented: $showAddContact, onDismiss: openAddedChat) {
          AddContactView { contactID in
            pendingAddedChatID = contactID
            showAddContact = false
          }
        }
        .alert(
          "Remove Contact?", isPresented: removeAlertBinding, presenting: contactToRemove
        ) { contact in
          Button("Remove", role: .destructive) { removalFailed = !session.removeContact(contact) }
          Button("Cancel", role: .cancel) {}
        } message: { contact in
          Text(removalConsequence(contact))
        }
        .alert("Contact Not Removed", isPresented: $removalFailed) {
          Button("OK", role: .cancel) {}
        } message: {
          Text("Pigeon could not finish removing this contact. Try again.")
        }
    }
  }

  private func removalConsequence(_ contact: Contact) -> String {
    "This forgets \(contact.displayName) and deletes your conversation from "
      + "\(session.deletionReach). You'll need to scan their QR code again to reach them."
  }

  private func openAddedChat() {
    guard let contactID = pendingAddedChatID else { return }
    pendingAddedChatID = nil
    onOpenChat(contactID)
  }

  @ViewBuilder
  private var content: some View {
    if contacts.isEmpty {
      emptyState
    } else {
      contactList
    }
  }

  private var contactList: some View {
    List {
      ForEach(contacts) { contact in
        Button {
          session.startConversation(with: contact)
          onOpenChat(contact.id)
        } label: {
          ContactBookRow(contact: contact)
        }
        .buttonStyle(.plain)
        .listRowInsets(EdgeInsets(top: 8, leading: 16, bottom: 8, trailing: 16))
        .swipeActions(edge: .trailing) {
          Button(role: .destructive) {
            contactToRemove = contact
          } label: {
            Label("Remove", systemImage: "trash")
          }
        }
      }
    }
    .listStyle(.plain)
  }

  private var emptyState: some View {
    VStack(spacing: 20) {
      Image(systemName: "person.crop.circle.badge.plus")
        .font(.system(size: 64, weight: .light))
        .foregroundStyle(.tint)
      VStack(spacing: 6) {
        Text("No contacts yet")
          .font(.title3.weight(.semibold))
        Text("Scan someone nearby or exchange Pigeon contact links from anywhere.")
          .font(.callout)
          .foregroundStyle(.secondary)
          .multilineTextAlignment(.center)
      }
      Button {
        showAddContact = true
      } label: {
        Label("Add Contact", systemImage: "plus")
          .font(.body.weight(.semibold))
          .padding(.horizontal, 8)
      }
      .buttonStyle(.borderedProminent)
      .controlSize(.large)
      .buttonBorderShape(.capsule)
    }
    .padding(40)
    .frame(maxWidth: .infinity, maxHeight: .infinity)
  }

  @ToolbarContentBuilder
  private var toolbarContent: some ToolbarContent {
    ToolbarItem(placement: .topBarLeading) {
      Button("Done") { dismiss() }
    }
    ToolbarItem(placement: .topBarTrailing) {
      Button {
        showAddContact = true
      } label: {
        Image(systemName: "qrcode.viewfinder")
          .font(.title3)
      }
      .accessibilityLabel("Add contact")
    }
  }

  private var removeAlertBinding: Binding<Bool> {
    Binding(
      get: { contactToRemove != nil },
      set: { if !$0 { contactToRemove = nil } })
  }
}

private struct ContactBookRow: View {
  @Environment(SessionManager.self) private var session
  let contact: Contact

  var body: some View {
    HStack(spacing: 14) {
      Avatar(mark: .initials(contact.displayName), seed: contact.id, size: 44)
      VStack(alignment: .leading, spacing: 3) {
        HStack(spacing: 5) {
          Text(contact.displayName)
            .font(.headline)
            .lineLimit(1)
          VerifiedBadge(verified: session.isVerifiedInPerson(contact))
        }
        if !session.isVerifiedInPerson(contact) {
          Text("Not verified in person")
            .font(.caption)
            .foregroundStyle(.orange)
        }
      }
      Spacer(minLength: 4)
      if session.hasConversation(contact) {
        Image(systemName: "bubble.left.fill")
          .font(.caption)
          .foregroundStyle(.secondary)
          .accessibilityLabel("Has open conversation")
      }
    }
    .padding(.vertical, 2)
    .contentShape(Rectangle())
  }
}
