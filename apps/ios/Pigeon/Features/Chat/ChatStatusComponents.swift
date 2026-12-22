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
      ConnectionSummary(contact: contact)
    }
    .font(.footnote)
    .padding(.horizontal)
    .padding(.vertical, 6)
    .background(.bar)
  }

}

/// How a chat's messages travel, or what stops them.
enum ChatLink: Equatable {
  case connectivityOff
  case contactHasNoRelay
  case noRelayOfMine
  case connecting
  case relay(host: String)
}

struct ConnectionSummary: View {
  @Environment(SessionManager.self) private var session
  let contact: Contact

  var body: some View {
    let reachable = session.isReachable(contact)
    HStack(spacing: 6) {
      Image(systemName: "globe")
      Text(detail)
      Spacer()
      Circle()
        .fill(reachable ? Color.green : Color.secondary)
        .frame(width: 6, height: 6)
        .accessibilityLabel(reachable ? "Connected" : "Not connected")
    }
    .font(.caption2)
    .foregroundStyle(.secondary)
  }

  private var detail: String {
    switch session.link(to: contact) {
    case .connectivityOff: "Connectivity is off"
    case .contactHasNoRelay:
      "\(contact.displayName) has no relay. Messages wait until they share a new contact link."
    case .noRelayOfMine: "No relay is on, so replies cannot reach you."
    case .connecting: "Relay · connecting…"
    case .relay(let host): "Relay · \(host)"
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
