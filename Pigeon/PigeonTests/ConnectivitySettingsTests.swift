import Foundation
import XCTest

@testable import Pigeon

final class ConnectivitySettingsTests: XCTestCase {

  func testConnectivityDefaultsOnAndPersistsFaradayChoice() throws {
    let suite = "ConnectivitySettingsTests-\(UUID().uuidString)"
    let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
    defer { defaults.removePersistentDomain(forName: suite) }

    XCTAssertTrue(ConnectivitySettings.isEnabled(in: defaults))

    ConnectivitySettings.setEnabled(false, in: defaults)

    XCTAssertFalse(ConnectivitySettings.isEnabled(in: defaults))
  }
}
