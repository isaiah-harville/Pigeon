import SwiftUI

struct MenuView: View {
  @Environment(SessionManager.self) private var session
  @Environment(IdentityManager.self) private var identity
  @Environment(\.dismiss) private var dismiss

  @AppStorage("pigeon.appearance") private var appearanceValue = AppAppearance.system.rawValue
  @AppStorage(LinkPreviewSettings.key) private var linkPreviewsEnabled = true

  var body: some View {
    NavigationStack {
      menuList
        .navigationTitle("Menu")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar { doneToolbar }
        .opensOwnDevices()
    }
  }

  private var menuList: some View {
    List {
      identityCardSection
      connectivitySection
      appearanceSection
      linkPreviewSection
      historySection
      advancedSection
      activitySection
      linksSection
    }
  }

  @ViewBuilder
  private var historySection: some View {
    if session.cloudHistory != nil || session.linksDevices {
      Section {
        NavigationLink(value: DevicesAndHistoryPage()) {
          Label("Devices and history", systemImage: "clock.arrow.circlepath")
        }
      }
    }
  }

  private var advancedSection: some View {
    Section {
      NavigationLink {
        AdvancedSettingsView()
      } label: {
        Label("Advanced Settings", systemImage: "gearshape.2")
      }
    }
  }

  private var connectivitySection: some View {
    Section {
      NavigationLink {
        RelaySettingsView()
      } label: {
        relayRow
      }
    } header: {
      Text("Connectivity")
    } footer: {
      Text(relayFooter)
    }
  }

  private var relayRow: some View {
    HStack {
      Label("Internet relays", systemImage: "antenna.radiowaves.left.and.right")
      Spacer()
      HStack(spacing: 6) {
        Circle().fill(relayColor).frame(width: 8, height: 8)
        Text(relayText).foregroundStyle(.secondary)
      }
    }
  }

  private var relayFooter: String {
    """
    Relays store encrypted messages until your contacts' phones pick them up. \
    They are federated and open source, so you can host your own.
    """
  }

  private var identityCardSection: some View {
    Section {
      NavigationLink {
        IdentityQRView()
      } label: {
        identityCard
      }
    }
  }

  private var identityCard: some View {
    HStack(spacing: 14) {
      Avatar(
        mark: .initials(session.myName),
        seed: identity.publicKey,
        size: 56)
      VStack(alignment: .leading, spacing: 2) {
        Text(session.myName.isEmpty ? "You" : session.myName)
          .font(.title3.weight(.semibold))
        Label("Show my QR code", systemImage: "qrcode")
          .font(.subheadline)
          .foregroundStyle(.secondary)
      }
    }
    .padding(.vertical, 4)
  }

  private var appearanceSection: some View {
    Section("Appearance") {
      Picker("Appearance", selection: $appearanceValue) {
        ForEach(AppAppearance.allCases) { appearance in
          Text(appearance.label).tag(appearance.rawValue)
        }
      }
      .pickerStyle(.segmented)
    }
  }

  private var linkPreviewSection: some View {
    Section {
      Toggle(isOn: $linkPreviewsEnabled) {
        Label("Link Previews", systemImage: "link")
      }
    } header: {
      Text("Privacy")
    } footer: {
      Text(
        "When you send a link, your phone loads the page without cookies and sends its title "
          + "and description inside the encrypted message. The people you message never load it.")
    }
  }

  private var linksSection: some View {
    Section {
      Link(destination: URL(string: "https://pigeonwire.app/")!) {
        Label("Pigeon website", systemImage: "globe")
      }
      Link(destination: URL(string: "https://github.com/isaiah-harville/Pigeon")!) {
        Label("GitHub repository", systemImage: "chevron.left.forwardslash.chevron.right")
      }
    } header: {
      Text("Links")
    }
  }

  @ViewBuilder
  private var activitySection: some View {
    if !session.log.isEmpty {
      Section("Activity") {
        ForEach(Array(session.log.suffix(12).enumerated()), id: \.offset) { _, line in
          Text(line)
            .font(.caption)
            .foregroundStyle(.secondary)
        }
      }
    }
  }

  @ToolbarContentBuilder
  private var doneToolbar: some ToolbarContent {
    ToolbarItem(placement: .confirmationAction) {
      Button("Done") { dismiss() }
    }
  }

}

extension MenuView {
  private var relayColor: Color {
    switch session.relayLinkState {
    case .online: return .green
    case .connecting: return .orange
    case .failed: return .red
    case .incompatible: return .red
    case .disabled: return .secondary
    }
  }

  private var relayText: String {
    switch session.relayLinkState {
    case .online: return "Connected"
    case .connecting: return "Connecting…"
    case .failed: return "Not connected"
    case .incompatible: return "Incompatible"
    case .disabled: return "Off"
    }
  }

}
