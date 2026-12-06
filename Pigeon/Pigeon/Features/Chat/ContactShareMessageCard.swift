import SwiftUI

/// A Pigeon contact card shared as a message, with Add Contact.
struct ContactShareMessageCard: View {
  @Environment(SessionManager.self) private var session
  let card: ContactCard

  private var alreadyAdded: Bool {
    session.contacts.contains { $0.id == card.memberID }
  }

  var body: some View {
    VStack(alignment: .leading, spacing: 8) {
      Label("Pigeon Contact", systemImage: "person.crop.circle.badge.plus")
        .font(.caption.weight(.semibold))
      Text(card.name.isEmpty ? "Unnamed" : card.name)
        .font(.headline)
      Button(alreadyAdded ? "In Contacts" : "Add Contact") {
        _ = session.addContact(card, admission: .outgoingRequest)
      }
      .buttonStyle(.bordered)
      .disabled(alreadyAdded)
    }
    .foregroundStyle(.primary)
    .frame(minWidth: 190, alignment: .leading)
  }
}
