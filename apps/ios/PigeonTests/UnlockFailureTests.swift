import Foundation
import PigeonClientSDK
import XCTest

@testable import Pigeon

final class UnlockFailureTests: XCTestCase {
  func testAFullPhoneIsToldToFreeSpaceHoweverTheWriteFailed() {
    let failures: [any Error] = [
      SessionPersistenceError.unreadableStore, MessagingError.Core(message: "not saved"),
      CocoaError(.fileWriteOutOfSpace),
    ]
    for error in failures {
      XCTAssertTrue(
        UnlockFailure.message(for: error, storageIsFull: true).contains("Free up some space"))
      XCTAssertFalse(
        UnlockFailure.message(for: error, storageIsFull: false).contains("Free up some space"))
    }
  }

  func testAFailedFaceIDIsNotBlamedOnStorage() {
    XCTAssertEqual(
      UnlockFailure.message(for: VaultError.authenticationFailed, storageIsFull: true),
      "Couldn't unlock. Please try again.")
  }

  func testADeviceWithRoomIsNotFullAndTheProbeLeavesNothingBehind() throws {
    let directory = FileManager.default.temporaryDirectory
      .appendingPathComponent(UUID().uuidString)
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: directory) }
    XCTAssertFalse(UnlockFailure.storageIsFull(near: directory))
    XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: directory.path), [])
  }
}
