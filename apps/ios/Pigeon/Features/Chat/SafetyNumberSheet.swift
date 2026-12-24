import SwiftUI

/// The number to compare with a contact, or one for each device they use.
struct SafetyNumberSheet: View {
  @Environment(SessionManager.self) private var session
  @Environment(\.dismiss) private var dismiss
  let contact: Contact

  private var numbers: [DeviceSafetyNumber] { session.safetyNumbers(with: contact) }

  var body: some View {
    NavigationStack {
      ScrollView { details.padding() }
        .navigationTitle(numbers.count > 1 ? "Safety Numbers" : "Safety Number")
        .toolbar {
          ToolbarItem(placement: .confirmationAction) {
            Button("Done") { dismiss() }
          }
        }
    }
  }

  private var details: some View {
    VStack(spacing: 24) {
      Text(explanation)
        .font(.footnote)
        .foregroundStyle(.secondary)
        .multilineTextAlignment(.center)
      ForEach(numbers) { number in
        DeviceSafetyNumberView(number: number, isOnlyOne: numbers.count == 1) {
          session.markVerifiedInPerson(contact, device: number.device)
          if numbers.count == 1 { dismiss() }
        }
      }
    }
  }

  private var explanation: String {
    guard numbers.count > 1 else {
      return """
        Compare this with \(contact.displayName) in person. If the numbers match on both devices, \
        no one is intercepting your conversation.
        """
    }
    return """
      \(contact.displayName) uses \(numbers.count) devices, and each has its own number. Compare \
      each one in person. \(contact.displayName) is verified once you have compared them all.
      """
  }
}

private struct DeviceSafetyNumberView: View {
  let number: DeviceSafetyNumber
  let isOnlyOne: Bool
  let onVerify: () -> Void

  var body: some View {
    VStack(spacing: 12) {
      if !isOnlyOne {
        HStack(spacing: 5) {
          Text(number.name.isEmpty ? "Unnamed device" : number.name).font(.headline)
          VerifiedBadge(verified: number.state == .verified, font: .callout)
        }
        .accessibilityElement(children: .combine)
      }
      Text(number.number)
        .font(.title3.monospaced())
        .multilineTextAlignment(.center)
      switch number.state {
      case .unverified:
        Button(action: onVerify) {
          Label("Mark as Verified", systemImage: "checkmark.shield.fill")
            .frame(maxWidth: .infinity)
        }
        .buttonStyle(.borderedProminent)
        .padding(.top, 4)
      case .unreached:
        Text("You can verify this device once it has answered.")
          .font(.footnote)
          .foregroundStyle(.secondary)
      case .verified: EmptyView()
      }
    }
  }
}
