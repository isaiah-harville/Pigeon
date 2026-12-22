import PigeonClientSDK
import PigeonFFI
import XCTest

@testable import Pigeon

final class PairwiseInboundFailureTests: XCTestCase {
  func testMessagesThatCanNeverDecryptAreReleasedFromTheRelay() {
    let permanent: [PigeonError] = [
      .InvalidKey, .InvalidSignature, .MalformedBundle, .Decryption, .ResourceLimit,
      .UnsupportedVersion, .LegacyContactCard, .GroupPolicy, .Mls,
    ]
    for error in permanent {
      XCTAssertEqual(
        TransportMessageDisposition(pairwiseFailure: error), .consumed, "\(error)")
    }
  }

  func testFailuresOfThisDeviceKeepTheRelayCopyForRetry() {
    let transient: [PigeonError] = [
      .ClientFull, .GroupBusy, .Entropy, .Serialization, .Persistence, .Identity,
    ]
    for error in transient {
      XCTAssertEqual(
        TransportMessageDisposition(pairwiseFailure: error), .retryAfterRestart, "\(error)")
    }
  }

  func testPlatformFailuresKeepTheRelayCopyForRetry() {
    XCTAssertEqual(
      TransportMessageDisposition(pairwiseFailure: PlatformError.Unavailable),
      .retryAfterRestart)
    XCTAssertEqual(
      TransportMessageDisposition(pairwiseFailure: CocoaError(.fileWriteUnknown)),
      .retryAfterRestart)
  }
}
