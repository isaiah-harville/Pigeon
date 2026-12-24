import SwiftUI

/// A contact's details from their 1:1 chat: trust, notifications, and block.
struct ContactInfoView: View {
  @Environment(SessionManager.self) private var session
  @Environment(\.dismiss) private var dismiss
  let contact: Contact

  @State private var showSafetyNumber = false
  @State private var confirmBlock = false

  var body: some View {
    NavigationStack {
      Form {
        header
        Section {
          Button {
            showSafetyNumber = true
          } label: {
            Label("Safety Number", systemImage: "checkmark.shield")
          }
        }
        MuteSettingsSection(conversation: .direct(contact.id))
        ReadReceiptsSection(conversation: .direct(contact.id))
        blockSection
      }
      .navigationTitle("Contact Info")
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
      }
    }
    .sheet(isPresented: $showSafetyNumber) {
      SafetyNumberSheet(
        number: session.safetyNumber(with: contact), name: contact.displayName,
        isVerified: session.isVerifiedInPerson(contact)
      ) { session.markVerifiedInPerson(contact) }
    }
    .blockConfirmation(
      name: contact.displayName, deletesFrom: session.deletionReach, isPresented: $confirmBlock
    ) {
      session.blockContact(contact)
      dismiss()
    }
  }

  private var blockSection: some View {
    Section {
      Button(role: .destructive) {
        confirmBlock = true
      } label: {
        Label("Block \(contact.displayName)", systemImage: "hand.raised")
          .foregroundStyle(.red)
      }
    } footer: {
      Text(BlockConfirmation.consequence(
        name: contact.displayName, deletesFrom: session.deletionReach))
    }
  }

  private var header: some View {
    Section {
      HStack(spacing: 16) {
        Avatar(mark: .initials(contact.displayName), seed: contact.id, size: 64)
        VStack(alignment: .leading, spacing: 4) {
          HStack(spacing: 5) {
            Text(contact.displayName).font(.title3.weight(.semibold))
            VerifiedBadge(verified: session.isVerifiedInPerson(contact), font: .callout)
          }
          Text(session.isVerifiedInPerson(contact) ? "Verified in person" : "Not verified")
            .font(.footnote)
            .foregroundStyle(.secondary)
        }
      }
      .accessibilityElement(children: .combine)
    }
  }
}
