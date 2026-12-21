import UIKit
import XCTest

@testable import Pigeon

@MainActor
final class PrivacyShieldTests: XCTestCase {
  private func scene() throws -> UIWindowScene {
    try XCTUnwrap(UIApplication.shared.connectedScenes.first as? UIWindowScene)
  }

  func testCaptureAlwaysCoversAndTheAppSwitcherCoversAnOpenApp() {
    func cover(
      _ captured: Bool, _ activation: UIScene.ActivationState, _ hidesInactive: Bool
    ) -> PrivacyShieldWindow.Cover? {
      PrivacyShieldWindow.cover(
        captured: captured, activation: activation, hidesInactive: hidesInactive)
    }
    XCTAssertEqual(cover(true, .foregroundActive, false), .capture)
    XCTAssertEqual(cover(true, .foregroundInactive, false), .capture)
    XCTAssertNil(cover(false, .foregroundActive, true))
    XCTAssertEqual(cover(false, .foregroundInactive, true), .inactive)
    XCTAssertNil(cover(false, .foregroundInactive, false), "Face ID makes the scene inactive")
    XCTAssertEqual(cover(false, .background, false), .inactive, "iOS takes the switcher picture")
  }

  func testLeavingTheAppCoversItAboveEveryAppWindowUntilItIsActiveAgain() throws {
    let scene = try scene()
    let window = UIWindow(windowScene: scene)
    window.rootViewController = UIViewController()
    window.isHidden = false
    var hidesInactive = true
    let anchor = PrivacyShieldAnchorView { hidesInactive }
    window.rootViewController?.view.addSubview(anchor)
    let shield = try XCTUnwrap(anchor.shield)
    defer { window.isHidden = true }
    let center = NotificationCenter.default

    center.post(name: UIScene.didActivateNotification, object: scene)
    XCTAssertTrue(shield.isHidden)

    center.post(name: UIScene.willDeactivateNotification, object: scene)
    XCTAssertFalse(shield.isHidden)
    XCTAssertGreaterThan(shield.windowLevel, .alert)

    center.post(name: UIScene.didActivateNotification, object: scene)
    XCTAssertTrue(shield.isHidden)

    hidesInactive = false
    center.post(name: UIScene.willDeactivateNotification, object: scene)
    XCTAssertTrue(shield.isHidden, "a Face ID prompt does not blank the app")
    center.post(name: UIScene.didEnterBackgroundNotification, object: scene)
    XCTAssertFalse(shield.isHidden)
    center.post(name: UIScene.didActivateNotification, object: scene)
  }
}
