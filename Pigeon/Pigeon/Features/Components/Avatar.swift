import SwiftUI

struct Avatar: View {
  enum Mark {
    case initials(String)
    case group
  }

  let mark: Mark
  let seed: Data
  var size: CGFloat = 52

  var body: some View {
    Circle()
      .fill(
        LinearGradient(
          colors: gradient,
          startPoint: .topLeading,
          endPoint: .bottomTrailing
        )
      )
      .frame(width: size, height: size)
      .overlay {
        switch mark {
        case .initials(let name):
          Text(Self.initials(of: name))
            .font(.system(size: size * 0.4, weight: .semibold, design: .rounded))
            .foregroundStyle(.white)
        case .group:
          Image(systemName: "bird.fill")
            .font(.system(size: size * 0.45, weight: .semibold))
            .foregroundStyle(.white)
            .accessibilityHidden(true)
        }
      }
      .shadow(color: .black.opacity(0.12), radius: 3, y: 1)
  }

  private static func initials(of name: String) -> String {
    let parts = name.split(separator: " ").prefix(2)
    let letters = parts.compactMap(\.first).map(String.init).joined()
    return letters.isEmpty ? "?" : letters.uppercased()
  }

  private var gradient: [Color] {
    let hue = Double(seed.first ?? 0) / 255.0
    return [
      Color(hue: hue, saturation: 0.55, brightness: 0.92),
      Color(hue: hue, saturation: 0.78, brightness: 0.66),
    ]
  }
}
