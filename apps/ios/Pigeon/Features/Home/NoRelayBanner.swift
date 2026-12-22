import SwiftUI

/// Shown while no relay is on. Contacts then have nowhere to leave messages for
/// this device.
struct NoRelayBanner: View {
  var body: some View {
    NavigationLink {
      RelaySettingsView()
    } label: {
      HStack(spacing: 10) {
        Image(systemName: "exclamationmark.triangle.fill")
          .foregroundStyle(.orange)
        VStack(alignment: .leading, spacing: 2) {
          Text("You can't receive messages")
            .font(.subheadline.weight(.semibold))
          Text("Pigeon delivers over relays, and none is on. Turn one on.")
            .font(.footnote)
            .foregroundStyle(.secondary)
        }
        Spacer(minLength: 4)
        Image(systemName: "chevron.right")
          .font(.footnote.weight(.semibold))
          .foregroundStyle(.tertiary)
      }
      .multilineTextAlignment(.leading)
      .padding(.horizontal, 16)
      .padding(.vertical, 10)
      .background(.bar)
      .contentShape(Rectangle())
    }
    .buttonStyle(.plain)
  }
}
