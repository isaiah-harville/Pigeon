import PigeonFFI
import XCTest

@testable import Pigeon

final class MeshReassemblyTests: XCTestCase {

  private let limits = meshLimits()

  func testFragmentPayloadHeldAcrossLinksStaysWithinTheMeshBudget() throws {
    let reassembler = Reassembler()
    let payload = Data(repeating: 0x42, count: Int(limits.maxMessageBytes) - 1)
    for _ in 0..<20 {
      _ = try reassembler.ingest(
        Fragment(messageId: 1, index: 0, count: 2, payload: payload), from: UUID())
      XCTAssertLessThanOrEqual(reassembler.pendingBytes(), UInt64(limits.maxPendingBytes))
    }
  }

  func testClosingALinkFreesItsIncompleteMessages() throws {
    let reassembler = Reassembler()
    let closed = UUID()
    let open = UUID()
    for link in [closed, open] {
      _ = try reassembler.ingest(
        Fragment(messageId: 1, index: 0, count: 2, payload: Data(count: 100)), from: link)
    }
    reassembler.drop(closed)
    XCTAssertEqual(reassembler.pendingBytes(), 100)
  }

  func testAMessageOverTheMeshLimitIsRefusedBeforeFragmenting() {
    let oversize = Data(count: Int(limits.maxMessageBytes) + 1)
    XCTAssertThrowsError(try Fragmenter().fragment(oversize, maxPayloadPerFragment: 175)) {
      guard case MeshError.TooLarge = $0 else {
        return XCTFail("expected MeshError.TooLarge, got \($0)")
      }
    }
  }
}
