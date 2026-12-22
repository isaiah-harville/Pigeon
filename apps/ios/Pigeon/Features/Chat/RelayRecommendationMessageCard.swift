import SwiftUI

struct RelayRecommendationMessageCard: View {
  let urls: [String]
  let mine: Bool

  var body: some View {
    VStack(alignment: .leading, spacing: 9) {
      Label(mine ? "Relay Shared" : "Shared Relay", systemImage: "server.rack")
        .font(.caption.weight(.semibold))
      ForEach(urls, id: \.self) { string in
        if let url = URL(string: string) {
          RelayRecommendationRow(url: url, mine: mine)
        }
      }
    }
    .foregroundStyle(mine ? .white : .primary)
    .frame(minWidth: 210, alignment: .leading)
  }
}

private struct RelayRecommendationRow: View {
  @Environment(SessionManager.self) private var session
  let url: URL
  let mine: Bool

  @State private var probe: RelayPinger.Ping?
  @State private var showProbeWarning = false

  private var configured: Bool {
    RelaySettings.entries().contains { $0.url == url && $0.enabled }
  }

  var body: some View {
    VStack(alignment: .leading, spacing: 6) {
      Text(url.host ?? url.absoluteString).font(.subheadline.weight(.semibold))
      probeStatus
      if !mine { actions }
    }
    .confirmationDialog(
      "Check this relay?", isPresented: $showProbeWarning, titleVisibility: .visible
    ) {
      Button("Check Relay") { startProbe() }
      Button("Cancel", role: .cancel) {}
    } message: {
      Text(
        "Connecting can reveal your IP address and timing to this endpoint. "
          + "Only continue if you recognize it.")
    }
  }

  @ViewBuilder
  private var probeStatus: some View {
    switch probe {
    case nil:
      Text("Not checked").foregroundStyle(.secondary)
    case .some(.measuring):
      Label("Checking PigeonWire…", systemImage: "hourglass")
    case .some(.failed(let problem)):
      Label(problem.advice ?? "Relay unavailable", systemImage: "exclamationmark.triangle")
        .foregroundStyle(.orange)
    case .some(.available(let milliseconds, _)):
      Label("PigeonWire compatible · \(milliseconds) ms", systemImage: "checkmark.circle")
        .foregroundStyle(.green)
    }
  }

  @ViewBuilder
  private var actions: some View {
    if configured {
      Label("Added", systemImage: "checkmark").font(.caption)
    } else if probe == nil {
      Button("Check Relay") {
        showProbeWarning = true
      }
      .buttonStyle(.bordered)
    } else {
      Button("Add Relay") { addRelay() }
        .buttonStyle(.bordered)
        .disabled(!isCompatible)
    }
  }

  private var isCompatible: Bool {
    if case .some(.available) = probe { true } else { false }
  }

  private func addRelay() {
    guard isCompatible else { return }
    var entries = RelaySettings.entries()
    if let index = entries.firstIndex(where: { $0.url == url }) {
      entries[index].enabled = true
    } else {
      entries.append(RelayEntry(url: url, enabled: true))
    }
    session.setRelayEntries(entries)
  }

  private func startProbe() {
    probe = .measuring
    Task { probe = await RelayPinger.probe(url) }
  }
}
