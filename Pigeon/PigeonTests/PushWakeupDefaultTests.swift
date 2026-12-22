import Foundation
import XCTest

@testable import Pigeon

@MainActor
final class PushWakeupDefaultTests: XCTestCase {
  private var suite = ""
  private var defaults: UserDefaults!

  override func setUpWithError() throws {
    suite = "PushWakeupDefaultTests-\(UUID().uuidString)"
    defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
  }

  override func tearDown() {
    defaults.removePersistentDomain(forName: suite)
    super.tearDown()
  }

  func testAFreshInstallHasPushWakeupsOnAndStartupEnablesThem() {
    var enabled = 0

    StartupBootstrap.startPushWakeups(defaults: defaults) { enabled += 1 }

    XCTAssertTrue(RelaySettings.isPushEnabled(in: defaults))
    XCTAssertEqual(enabled, 1)
  }

  func testStartupLeavesPushWakeupsOffAfterTheUserTurnsThemOff() {
    var enabled = 0
    RelaySettings.setPushEnabled(false, in: defaults)

    StartupBootstrap.startPushWakeups(defaults: defaults) { enabled += 1 }

    XCTAssertFalse(RelaySettings.isPushEnabled(in: defaults))
    XCTAssertEqual(enabled, 0)
  }

  func testLaunchingLeavesTheRegisteredTokenAloneUntilAPNsAnswers() {
    let manager = RemoteNotificationManager()
    var reported: [String?] = []

    manager.onToken = { reported.append($0) }
    XCTAssertEqual(reported, [], "nil would unregister a valid token at every relay")

    manager.didRegister(tokenData: Data([0xAA, 0x11]))
    XCTAssertEqual(reported, ["aa11"])
    manager.disable()
    XCTAssertEqual(reported, ["aa11", nil], "turning pushes off unregisters the token")
  }
}
