import SwiftUI

struct RelaySettingsView: View {
  @Environment(SessionManager.self) private var session

  @State private var entries: [RelayEntry] = []
  @State private var newURL = ""
  @State private var pinger = RelayPinger()
  @State private var pushEnabled = RelaySettings.pushEnabled
  @State private var showHostingDocs = false

  var body: some View {
    relayList
      .navigationTitle("Relays")
      .navigationBarTitleDisplayMode(.inline)
      .onAppear {
        entries = session.relayEntries
        pinger.start(urls: entries.filter(\.enabled).map(\.url))
      }
      .onDisappear { pinger.stop() }
      .onChange(of: entries) { _, updated in
        pinger.start(urls: updated.filter(\.enabled).map(\.url))
      }
      .docsBrowser(DocsLink.hostARelay, isPresented: $showHostingDocs)
  }

  private var relayList: some View {
    List {
      statusSection
      relaysSection
      hostingSection
      pushSection
    }
    .animation(.default, value: sortedEntries)
  }

  private var hostingSection: some View {
    Section {
      Button {
        showHostingDocs = true
      } label: {
        HStack {
          Label("How to host a relay", systemImage: "server.rack")
          Spacer()
          Image(systemName: "arrow.up.right.square")
            .foregroundStyle(.secondary)
        }
        .contentShape(Rectangle())
      }
    } footer: {
      Text(
        """
        Run your own relay so your messages don't depend on anyone else's \
        server. The guide opens in Pigeon.
        """
      )
    }
  }

  private var pushSection: some View {
    Section {
      Toggle("Push wake-ups", isOn: $pushEnabled)
        .onChange(of: pushEnabled) { _, on in session.setPushEnabled(on) }
    } header: {
      Text("Notifications")
    } footer: {
      Text(
        """
        Let the official Pigeon relay wake the app with a notification when a \
        message is waiting, so it arrives even after the app is closed. The push \
        is content-free — it carries no sender or message, just a prompt to open \
        Pigeon. Your device gets a push token that the official relay (and Apple) \
        can link to "this mailbox has mail" — more metadata than the relay alone. \
        On by default; turn it off to rely on best-effort background reception. \
        Self-hosted relays don't push.
        """
      )
    }
  }

  private var statusSection: some View {
    Section {
      HStack(spacing: 8) {
        Circle().fill(stateColor).frame(width: 8, height: 8)
        Text(stateText).foregroundStyle(.secondary)
      }
    } header: {
      Text("Status")
    }
  }

  private var relaysSection: some View {
    Section {
      relaysRows
      addRelayRow
    } header: {
      Text("Relays")
    } footer: {
      Text(relaysFooter)
    }
  }

  private var sortedEntries: [RelayEntry] {
    entries.sorted { pingRank($0.url) < pingRank($1.url) }
  }

  private func pingRank(_ url: URL) -> Int {
    if case .available(let ms, _) = pinger.pings[url] { return ms }
    return .max
  }

  private var relaysRows: some View {
    ForEach(sortedEntries, id: \.url) { entry in
      relayRow(entry)
        .swipeActions(edge: .trailing) {
          if entry.url != RelaySettings.recommendedURL {
            Button(role: .destructive) {
              remove(entry)
            } label: {
              Label("Delete", systemImage: "trash")
            }
          }
        }
    }
  }

  private func relayRow(_ entry: RelayEntry) -> some View {
    Button {
      toggle(entry)
    } label: {
      HStack(spacing: 10) {
        Image(systemName: entry.enabled ? "checkmark.circle.fill" : "circle")
          .foregroundStyle(entry.enabled ? Color.accentColor : Color.secondary)
        relayEndpointLabel(entry)
        if entry.url == RelaySettings.recommendedURL {
          Image(systemName: "checkmark.seal.fill")
            .font(.footnote)
            .foregroundStyle(.tint)
            .accessibilityLabel("Verified Pigeon relay")
        }
        if !RelaySettings.isSecureEndpoint(entry.url) {
          Image(systemName: "exclamationmark.triangle.fill")
            .font(.footnote)
            .foregroundStyle(.orange)
            .accessibilityLabel("Not encrypted in transit")
        }
        Spacer(minLength: 8)
        pingLabel(entry.url)
      }
      .contentShape(Rectangle())
    }
    .buttonStyle(.plain)
  }

  private var addRelayRow: some View {
    HStack {
      TextField(RelaySettings.recommendedURL.absoluteString, text: $newURL)
        .textInputAutocapitalization(.never)
        .autocorrectionDisabled()
        .font(.callout.monospaced())
        .onSubmit(add)
      Button("Add", action: add)
        .disabled(RelayURL.parse(newURL) == nil || entries.count >= RelayURL.maximumCount)
    }
  }

  private var relaysFooter: String {
    """
    Enabled relays receive your direct messages. Sending can also connect to \
    relays your contacts advertise. Existing groups keep using their selected \
    group relay. Tap to enable or disable a relay; swipe to delete. A relay \
    never sees message content, but does see connection \
    metadata. Prefer wss:// — a ws:// relay is flagged, since without TLS that \
    metadata is exposed to the network too.
    """
  }

}

extension RelaySettingsView {

  private func relayEndpointLabel(_ entry: RelayEntry) -> some View {
    VStack(alignment: .leading, spacing: 2) {
      Text(entry.url.absoluteString)
        .font(.callout.monospaced())
        .lineLimit(1)
        .truncationMode(.middle)
        .foregroundStyle(entry.enabled ? .primary : .secondary)
      relayDetailLabel(entry)
    }
  }

  @ViewBuilder
  private func pingLabel(_ url: URL) -> some View {
    if let problem = problem(with: url) {
      updateLabel(problem.label)
    } else if case .available(let ms, _) = pinger.pings[url] {
      Text("\(ms) ms")
        .font(.caption.monospacedDigit())
        .foregroundStyle(pingColor(ms))
    } else {
      ProgressView().controlSize(.mini)
    }
  }

  /// A relay may answer here and still refuse messages, so what the running
  /// connection hit comes first.
  private func problem(with url: URL) -> RelayProblem? {
    if let problem = session.relayProblem(url) { return problem }
    guard case .failed(let problem) = pinger.pings[url] else { return nil }
    return problem
  }

  @ViewBuilder
  private func relayDetailLabel(_ entry: RelayEntry) -> some View {
    if entry.enabled, let advice = problem(with: entry.url)?.advice {
      Text(advice)
        .font(.caption)
        .foregroundStyle(.red)
    } else if case .available(_, let version) = pinger.pings[entry.url] {
      Text("Protocol \(version)")
        .font(.caption2.monospaced())
        .foregroundStyle(.secondary)
    }
  }

  private func updateLabel(_ text: String) -> some View {
    Text(text)
      .font(.caption)
      .foregroundStyle(.red)
  }

  private func pingColor(_ ms: Int) -> Color {
    switch ms {
    case ..<100: return .green
    case ..<300: return .orange
    default: return .red
    }
  }
}

extension RelaySettingsView {

  private func toggle(_ entry: RelayEntry) {
    guard let index = entries.firstIndex(where: { $0.url == entry.url }) else { return }
    entries[index].enabled.toggle()
    save()
  }

  private func remove(_ entry: RelayEntry) {
    guard entry.url != RelaySettings.recommendedURL else { return }
    entries.removeAll { $0.url == entry.url }
    save()
  }

  private func add() {
    guard let url = RelayURL.parse(newURL), entries.count < RelayURL.maximumCount,
      !entries.contains(where: { $0.url == url })
    else { return }
    entries.append(RelayEntry(url: url, enabled: true))
    newURL = ""
    save()
  }

  private func save() {
    session.setRelayEntries(entries)
  }

  private var stateColor: Color {
    switch session.relayLinkState {
    case .online: return .green
    case .connecting: return .orange
    case .failed: return .red
    case .incompatible: return .red
    case .disabled: return .secondary
    }
  }

  private var stateText: String {
    switch session.relayLinkState {
    case .online: return "Connected"
    case .connecting: return "Connecting…"
    case .failed: return "Not connected"
    case .incompatible: return "Incompatible with this app version"
    case .disabled: return "No relays enabled"
    }
  }
}
