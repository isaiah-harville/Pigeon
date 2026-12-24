import SwiftUI

/// Contact info and blocking for a 1:1 chat. The chat closes once the contact
/// is gone, since blocking forgets them.
struct ChatContactActions: ViewModifier {
  @Environment(SessionManager.self) private var session
  @Environment(\.dismiss) private var dismiss
  let contact: Contact
  @Binding var showInfo: Bool
  @Binding var confirmBlock: Bool

  private var isStillContact: Bool { session.contacts.contains { $0.id == contact.id } }

  func body(content: Content) -> some View {
    content
      .sheet(isPresented: $showInfo) { ContactInfoView(contact: contact) }
      .blockConfirmation(
        name: contact.displayName, deletesFrom: session.deletionReach, isPresented: $confirmBlock
      ) {
        session.blockContact(contact)
      }
      .onChange(of: isStillContact) { _, stillContact in
        if !stillContact { dismiss() }
      }
  }
}

/// The Contact section of a 1:1 chat's menu.
struct ChatContactMenuItems: View {
  let contact: Contact
  @Binding var showInfo: Bool
  @Binding var confirmBlock: Bool

  var body: some View {
    Button {
      showInfo = true
    } label: {
      Label("Contact Info", systemImage: "person.crop.circle")
    }
    Button(role: .destructive) {
      confirmBlock = true
    } label: {
      Label("Block \(contact.displayName)", systemImage: "hand.raised")
    }
  }
}
