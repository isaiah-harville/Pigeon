import CryptoKit
import XCTest

@testable import Pigeon

final class IdentityMoveChannelTests: XCTestCase {
  private func connectedPair(
    sourceMove: UUID = UUID(), destinationMove: UUID? = nil
  ) throws -> (IdentityMoveChannel, IdentityMoveChannel, String, String) {
    var source = try IdentityMoveChannel(role: .source, transferID: sourceMove)
    var destination = try IdentityMoveChannel(
      role: .destination, transferID: destinationMove ?? sourceMove)
    let hello = try XCTUnwrap(source.encapsulationKey)
    let (ciphertext, destinationCode) = try destination.accept(encapsulationKey: hello)
    let sourceCode = try source.complete(ciphertext: ciphertext)
    return (source, destination, sourceCode, destinationCode)
  }

  func testPeersAgreeOverMLKEMAndExchangeAuthenticatedFrames() throws {
    var (source, destination, sourceCode, destinationCode) = try connectedPair()
    XCTAssertEqual(sourceCode, destinationCode)
    XCTAssertEqual(sourceCode.count, 12)

    let frame = try source.seal(Data("state".utf8))
    XCTAssertEqual(try destination.open(frame), Data("state".utf8))
    XCTAssertThrowsError(try destination.open(frame))
    let reply = try destination.seal(Data("staged".utf8))
    XCTAssertEqual(try source.open(reply), Data("staged".utf8))
  }

  func testHandshakeMessagesHaveMLKEM768Sizes() throws {
    var source = try IdentityMoveChannel(role: .source, transferID: UUID())
    var destination = try IdentityMoveChannel(role: .destination, transferID: UUID())
    let hello = try XCTUnwrap(source.encapsulationKey)
    XCTAssertEqual(hello.count, 1_184)
    XCTAssertNil(destination.encapsulationKey)
    let (ciphertext, _) = try destination.accept(encapsulationKey: hello)
    XCTAssertEqual(ciphertext.count, 1_088)
    XCTAssertNoThrow(try source.complete(ciphertext: ciphertext))
  }

  func testWrongTransferAndTamperedFramesFail() throws {
    var (source, destination, sourceCode, destinationCode) = try connectedPair(
      destinationMove: UUID())
    XCTAssertNotEqual(sourceCode, destinationCode)
    var frame = try source.seal(Data("private".utf8))
    XCTAssertThrowsError(try destination.open(frame))
    frame[frame.count - 1] ^= 1
    XCTAssertThrowsError(try destination.open(frame))
  }

  func testAClassicalP256HelloIsRefused() throws {
    var destination = try IdentityMoveChannel(role: .destination, transferID: UUID())
    let uncompressedP256Point = Data([4]) + Data(repeating: 7, count: 64)

    XCTAssertThrowsError(try destination.accept(encapsulationKey: uncompressedP256Point)) {
      XCTAssertEqual($0 as? IdentityMoveChannelError, .invalidPeerKey)
    }
    XCTAssertThrowsError(try destination.seal(Data("archive".utf8)))
  }

  func testEachSideRefusesTheOtherSidesHandshakeStep() throws {
    var source = try IdentityMoveChannel(role: .source, transferID: UUID())
    var destination = try IdentityMoveChannel(role: .destination, transferID: UUID())
    let hello = try XCTUnwrap(source.encapsulationKey)

    XCTAssertThrowsError(try source.accept(encapsulationKey: hello))
    XCTAssertThrowsError(
      try destination.complete(ciphertext: Data(repeating: 1, count: 1_088)))
    XCTAssertThrowsError(try source.complete(ciphertext: Data(repeating: 1, count: 65)))
  }
}
