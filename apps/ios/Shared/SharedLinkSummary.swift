import SwiftUI

/// What a pending share holds, shown by the share extension and the app's
/// chat picker.
struct SharedLinkSummary: View {
  let link: SharedLink

  var body: some View {
    HStack(alignment: .top, spacing: 12) {
      Image(systemName: link.url == nil ? "text.quote" : "link")
        .font(.title3)
        .foregroundStyle(.tint)
        .frame(width: 28)
      VStack(alignment: .leading, spacing: 2) {
        if let text = link.text {
          Text(text).font(.subheadline).lineLimit(3)
        }
        if let url = link.url {
          Text(url.host() ?? url.absoluteString)
            .font(link.text == nil ? .subheadline.weight(.semibold) : .caption)
            .foregroundStyle(link.text == nil ? .primary : .secondary)
          if link.text == nil {
            Text(url.absoluteString).font(.caption).foregroundStyle(.secondary).lineLimit(2)
          }
        }
      }
    }
    .padding(.vertical, 4)
    .accessibilityElement(children: .combine)
  }
}
