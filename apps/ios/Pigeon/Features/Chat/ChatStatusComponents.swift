import SwiftUI

struct ChatStatusBanner: View {
  @Environment(SessionManager.self) private var session
  let contact: Contact

  private var isSecure: Bool { session.canUseCorePairwise(with: contact) }

  var body: some View {
    VStack(spacing: 2) {
      HStack(spacing: 6) {
        Image(systemName: isSecure ? "lock.fill" : "lock.open")
        Text(isSecure ? "End-to-end encrypted" : "Establishing secure session…")
        Spacer()
        if session.isEphemeral(contact) {
          Label("Ephemeral", systemImage: "clock.arrow.circlepath")
            .foregroundStyle(.orange)
        }
      }
      .foregroundStyle(isSecure ? .green : .secondary)
      DeliveryProblemNotice(contact: contact)
    }
    .font(.footnote)
    .padding(.horizontal)
    .padding(.vertical, 6)
    .background(.bar)
  }

}

/// What stops a chat's messages until someone changes a setting.
enum ChatDeliveryProblem: Equatable {
  case connectivityOff
  case contactHasNoRelay
  case noRelayOfMine
}

struct DeliveryProblemNotice: View {
  @Environment(SessionManager.self) private var session
  let contact: Contact

  var body: some View {
    if let problem = session.deliveryProblem(with: contact) {
      HStack(spacing: 6) {
        Image(systemName: "globe")
        Text(text(for: problem))
        Spacer()
      }
      .font(.caption2)
      .foregroundStyle(.secondary)
    }
  }

  private func text(for problem: ChatDeliveryProblem) -> String {
    switch problem {
    case .connectivityOff: "Connectivity is off"
    case .contactHasNoRelay:
      "\(contact.displayName) has no relay. Messages wait until they share a new contact link."
    case .noRelayOfMine: "No relay is on, so replies cannot reach you."
    }
  }
}

struct RelayPicker: View {
  @Environment(SessionManager.self) private var session
  let contact: Contact

  var body: some View {
    let relays = session.advertisedRelays(for: contact)
    if !relays.isEmpty {
      Picker("Relay", selection: selection) {
        Text("Automatic").tag(URL?.none)
        ForEach(relays, id: \.self) { url in
          Text(url.host ?? url.absoluteString).tag(URL?.some(url))
        }
      }
    }
  }

  private var selection: Binding<URL?> {
    Binding(
      get: { session.preferredRelay(for: contact) },
      set: { session.setPreferredRelay($0, for: contact) }
    )
  }
}
