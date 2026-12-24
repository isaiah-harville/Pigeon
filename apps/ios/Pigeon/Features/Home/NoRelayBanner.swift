import SwiftUI

/// Shown while no relay is on. Contacts then have nowhere to leave messages for
/// this device.
struct NoRelayBanner: View {
  var body: some View {
    NavigationLink {
      RelaySettingsView()
    } label: {
      BannerLabel(
        systemImage: "exclamationmark.triangle.fill", tint: .orange,
        title: "You can't receive messages",
        text: "Pigeon delivers over relays, and none is on. Turn one on.")
    }
    .buttonStyle(.plain)
  }
}
