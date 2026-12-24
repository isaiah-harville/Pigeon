import SwiftUI

/// What a line above the chat list says. Its link opens a screen.
struct BannerLabel: View {
  let systemImage: String
  let tint: Color
  let title: String
  let text: String

  var body: some View {
    HStack(spacing: 10) {
      Image(systemName: systemImage)
        .foregroundStyle(tint)
      VStack(alignment: .leading, spacing: 2) {
        Text(title)
          .font(.subheadline.weight(.semibold))
        Text(text)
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
}
