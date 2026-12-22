import XCTest

@testable import Pigeon

final class IdentityUpgradeFlowTests: XCTestCase {
  func testOnlyAConfirmationAfterTheRequestStartsTheUpgrade() {
    let start = IdentityUpgradeFlow.notice
    XCTAssertEqual(start.next(.confirm), .notice)
    XCTAssertEqual(start.next(.requestUpgrade), .confirming)
    XCTAssertEqual(start.next(.requestUpgrade).next(.confirm), .upgrading)
  }

  func testCancellingTheConfirmationReturnsToTheNoticeWithoutUpgrading() {
    let cancelled = IdentityUpgradeFlow.notice.next(.requestUpgrade).next(.cancel)
    XCTAssertEqual(cancelled, .notice)
    XCTAssertEqual(cancelled.next(.confirm), .notice)
  }

  func testDecliningPausesUntilTheUserReviewsTheNoticeAgain() {
    let paused = IdentityUpgradeFlow.notice.next(.decline)
    XCTAssertEqual(paused, .paused)
    for event: IdentityUpgradeFlow.Event in [.requestUpgrade, .confirm, .cancel, .upgradeFailed] {
      XCTAssertEqual(paused.next(event), .paused)
    }
    XCTAssertEqual(paused.next(.review), .notice)
  }

  func testAnUpgradeInProgressIgnoresEverythingButItsFailure() {
    let upgrading = IdentityUpgradeFlow.upgrading
    for event: IdentityUpgradeFlow.Event in [.requestUpgrade, .confirm, .cancel, .decline, .review]
    {
      XCTAssertEqual(upgrading.next(event), .upgrading)
    }
    XCTAssertEqual(upgrading.next(.upgradeFailed), .failed)
  }

  func testAFailedUpgradeNeedsAFreshConfirmationToRetry() {
    let failed = IdentityUpgradeFlow.failed
    XCTAssertEqual(failed.next(.confirm), .failed)
    XCTAssertEqual(failed.next(.requestUpgrade), .confirming)
    XCTAssertEqual(failed.next(.decline), .paused)
  }
}
