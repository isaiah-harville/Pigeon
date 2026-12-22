// UIKit cannot block still screenshots; it reports them only after capture.

import SwiftUI
import UIKit

extension View {
  /// Covers the whole scene, sheets and full-screen covers included, while the
  /// screen is recorded or mirrored and while the app switcher can show it.
  /// `hidesInactive` says whether to cover a scene that is only inactive, as
  /// it also is under a system prompt.
  func privacyShield(hidesInactive: @escaping () -> Bool) -> some View {
    background(PrivacyShieldAnchor(hidesInactive: hidesInactive))
  }
}

private struct PrivacyShieldAnchor: UIViewRepresentable {
  let hidesInactive: () -> Bool

  func makeUIView(context _: Context) -> PrivacyShieldAnchorView {
    PrivacyShieldAnchorView(hidesInactive: hidesInactive)
  }

  func updateUIView(_ view: PrivacyShieldAnchorView, context _: Context) {
    view.hidesInactive = hidesInactive
  }
}

/// Finds the scene its content is shown in and keeps one shield window there.
final class PrivacyShieldAnchorView: UIView {
  var hidesInactive: () -> Bool
  private(set) var shield: PrivacyShieldWindow?

  init(hidesInactive: @escaping () -> Bool) {
    self.hidesInactive = hidesInactive
    super.init(frame: .zero)
  }

  required init?(coder _: NSCoder) { nil }

  override func didMoveToWindow() {
    super.didMoveToWindow()
    guard shield?.windowScene !== window?.windowScene || shield == nil else { return }
    shield?.isHidden = true
    shield = window?.windowScene.map { scene in
      PrivacyShieldWindow(windowScene: scene) { [weak self] in self?.hidesInactive() ?? true }
    }
  }
}

/// A window of its own, because a sheet is drawn above everything in the
/// window that presents it. System prompts such as Face ID are drawn by iOS
/// above every app window.
final class PrivacyShieldWindow: UIWindow {
  enum Cover: Equatable {
    case capture
    case inactive
  }

  private let hidesInactive: () -> Bool
  private var activation: UIScene.ActivationState
  private let label = UILabel()
  private(set) var cover: Cover?

  init(windowScene: UIWindowScene, hidesInactive: @escaping () -> Bool) {
    self.hidesInactive = hidesInactive
    activation = windowScene.activationState
    super.init(windowScene: windowScene)
    windowLevel = .alert + 1
    rootViewController = makeCoverController()
    registerForTraitChanges([UITraitSceneCaptureState.self]) { (window: PrivacyShieldWindow, _) in
      window.update()
    }
    observe(UIScene.willDeactivateNotification, entering: .foregroundInactive)
    observe(UIScene.didEnterBackgroundNotification, entering: .background)
    observe(UIScene.willEnterForegroundNotification, entering: .foregroundInactive)
    observe(UIScene.didActivateNotification, entering: .foregroundActive)
    update()
  }

  required init?(coder _: NSCoder) { nil }

  static func cover(
    captured: Bool, activation: UIScene.ActivationState, hidesInactive: Bool
  ) -> Cover? {
    if captured { return .capture }
    switch activation {
    case .foregroundActive: return nil
    case .foregroundInactive: return hidesInactive ? .inactive : nil
    default: return .inactive
    }
  }

  private func observe(_ name: Notification.Name, entering state: UIScene.ActivationState) {
    NotificationCenter.default.addObserver(
      forName: name, object: windowScene, queue: nil
    ) { [weak self] _ in
      MainActor.assumeIsolated {
        self?.activation = state
        self?.update()
      }
    }
  }

  private func update() {
    cover = Self.cover(
      captured: traitCollection.sceneCaptureState == .active, activation: activation,
      hidesInactive: hidesInactive())
    label.text = cover == .capture ? "Screen capture hidden" : "Pigeon"
    isHidden = cover == nil
  }

  private func makeCoverController() -> UIViewController {
    let controller = UIViewController()
    controller.view.backgroundColor = .black
    let icon = UIImageView(image: UIImage(systemName: "eye.slash.fill"))
    icon.tintColor = .white
    icon.preferredSymbolConfiguration = UIImage.SymbolConfiguration(textStyle: .title1)
    label.textColor = .white
    label.font = .preferredFont(forTextStyle: .body)
    let stack = UIStackView(arrangedSubviews: [icon, label])
    stack.axis = .vertical
    stack.alignment = .center
    stack.spacing = 10
    stack.translatesAutoresizingMaskIntoConstraints = false
    controller.view.addSubview(stack)
    NSLayoutConstraint.activate([
      stack.centerXAnchor.constraint(equalTo: controller.view.centerXAnchor),
      stack.centerYAnchor.constraint(equalTo: controller.view.centerYAnchor),
    ])
    return controller
  }
}
