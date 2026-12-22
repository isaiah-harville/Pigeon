import SwiftUI
import UIKit

extension View {
  func maxBrightness() -> some View {
    modifier(MaxBrightnessModifier(active: true))
  }

  func maxBrightness(while active: Bool) -> some View {
    modifier(MaxBrightnessModifier(active: active))
  }
}

private struct MaxBrightnessModifier: ViewModifier {
  let active: Bool

  @State private var priorBrightness: CGFloat?

  func body(content: Content) -> some View {
    content
      .onAppear { if active { raise() } }
      .onChange(of: active) { _, isActive in
        if isActive { raise() } else { restore() }
      }
      .onDisappear { restore() }
  }

  private func raise() {
    guard priorBrightness == nil, let screen = Self.activeScreen else { return }
    priorBrightness = screen.brightness
    screen.brightness = 1.0
  }

  private func restore() {
    guard let prior = priorBrightness else { return }
    Self.activeScreen?.brightness = prior
    priorBrightness = nil
  }

  /// `UIScreen.main` is deprecated in iOS 26.
  private static var activeScreen: UIScreen? {
    UIApplication.shared.connectedScenes
      .compactMap { $0 as? UIWindowScene }
      .first { $0.activationState == .foregroundActive }?
      .screen
  }
}
