import Foundation
import XCTest

@testable import Pigeon

/// Stores mail the way the extension of versions before 2.6 did.
func fill(_ spool: EarlierSpool, _ envelopes: [String]) throws {
  try FileManager.default.createDirectory(at: spool.directory, withIntermediateDirectories: true)
  for (index, envelope) in envelopes.enumerated() {
    try Data(envelope.utf8).write(
      to: spool.directory.appendingPathComponent("\(index)-\(envelope.count).envelope"))
  }
}

final class EarlierSpoolTests: XCTestCase {
  private var root: URL!
  private var earlier: EarlierSpool!
  private var spool: URL!

  override func setUpWithError() throws {
    root = FileManager.default.temporaryDirectory
      .appendingPathComponent("earlier-spool-\(UUID().uuidString)", isDirectory: true)
    earlier = EarlierSpool(directory: root.appendingPathComponent("MailboxSpool"))
    spool = root.appendingPathComponent("Wake/spool")
  }

  override func tearDownWithError() throws { try? FileManager.default.removeItem(at: root) }

  private var moved: [String] {
    get throws {
      try FileManager.default.contentsOfDirectory(at: spool, includingPropertiesForKeys: nil)
        .sorted { $0.lastPathComponent < $1.lastPathComponent }
        .map { try String(decoding: Data(contentsOf: $0), as: UTF8.self) }
    }
  }

  func testEveryEnvelopeMovesAndNothingElseIsLeft() throws {
    try fill(earlier, ["one", "second"])
    for leftover in ["sealed", ".half.tmp"] {
      try Data().write(to: earlier.directory.appendingPathComponent(leftover))
    }
    try earlier.move(into: spool)
    XCTAssertEqual(try moved, ["one", "second"])
    XCTAssertFalse(FileManager.default.fileExists(atPath: earlier.directory.path))
    XCTAssertNoThrow(try earlier.move(into: spool))
  }

  func testAMoveCutShortFinishesWithOneCopyOfEach() throws {
    try fill(earlier, ["one", "second"])
    try FileManager.default.createDirectory(at: spool, withIntermediateDirectories: true)
    try Data("one".utf8).write(to: spool.appendingPathComponent("0-3.envelope"))
    try earlier.move(into: spool)
    XCTAssertEqual(try moved, ["one", "second"])
  }

  func testEnvelopesThatCannotMoveStay() throws {
    try fill(earlier, ["one"])
    try FileManager.default.createDirectory(
      at: spool.deletingLastPathComponent(), withIntermediateDirectories: true)
    try Data().write(to: spool)
    XCTAssertThrowsError(try earlier.move(into: spool))
    XCTAssertTrue(
      FileManager.default.fileExists(
        atPath: earlier.directory.appendingPathComponent("0-3.envelope").path))
  }
}
