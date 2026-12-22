import PigeonFFI
import XCTest

@testable import Pigeon

@MainActor
final class SafetyNumberTests: XCTestCase {
  private var nextSeed: UInt8 = 40

  private func member() throws -> Data {
    defer { nextSeed &+= 1 }
    return try makeCorePeer(seedByte: nextSeed).memberID
  }

  func testOrderIndependent() throws {
    let a = try member()
    let b = try member()
    XCTAssertEqual(
      try SafetyNumber.compute(localMemberID: a, remoteMemberID: b),
      try SafetyNumber.compute(localMemberID: b, remoteMemberID: a))
  }

  func testDeterministic() throws {
    let a = try member()
    let b = try member()
    XCTAssertEqual(
      try SafetyNumber.compute(localMemberID: a, remoteMemberID: b),
      try SafetyNumber.compute(localMemberID: a, remoteMemberID: b))
  }

  func testDistinctPairsDiffer() throws {
    let a = try member()
    XCTAssertNotEqual(
      try SafetyNumber.compute(localMemberID: a, remoteMemberID: try member()),
      try SafetyNumber.compute(localMemberID: a, remoteMemberID: try member()))
  }

  func testAMalformedMemberIDIsRefused() throws {
    XCTAssertThrowsError(
      try SafetyNumber.compute(localMemberID: try member(), remoteMemberID: Data([1, 2, 3])))
  }

  func testFormatIs60DigitsIn12GroupsOf5() throws {
    let number = try SafetyNumber.compute(localMemberID: try member(), remoteMemberID: try member())
    let groups = number.split(separator: " ")
    XCTAssertEqual(groups.count, 12)
    XCTAssertTrue(groups.allSatisfy { $0.count == 5 && $0.allSatisfy(\.isNumber) })
    XCTAssertEqual(number.filter(\.isNumber).count, 60)
  }
}
