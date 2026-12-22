import XCTest

@testable import Pigeon

final class TransportChannelTests: XCTestCase {
  func testLinksSavedByEarlierVersionsStillDecode() throws {
    let saved = #"[{"bluetooth":{}},{"localWiFi":{}},{"relay":{"host":"r.example"}}]"#

    let channels = try JSONDecoder().decode([TransportChannel].self, from: Data(saved.utf8))

    XCTAssertEqual(channels, [.bluetooth, .localWiFi, .relay(host: "r.example")])
  }

  func testAGroupNoticeSavedByAnEarlierVersionStillDecodes() throws {
    let saved = #"{"meshChanged":{"actor":"AQ==","enabled":true}}"#

    XCTAssertEqual(
      try JSONDecoder().decode(GroupStatusEvent.self, from: Data(saved.utf8)),
      .meshChanged(actor: Data([1]), enabled: true))
  }
}
