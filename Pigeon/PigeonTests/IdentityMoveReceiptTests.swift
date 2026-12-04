import CryptoKit
import XCTest

@testable import Pigeon

final class IdentityMoveReceiptTests: XCTestCase {
  func testRetirementReceiptBindsTransferAndArchiveDigest() throws {
    let identity = try IdentityManager(store: InMemoryKeyStore(seed: randomSeed()))
    let transferID = UUID()
    let digest = Data(SHA256.hash(data: Data("staged archive".utf8)))
    let signature = try identity.sign(
      IdentityMoveStage.retirementMessage(transferID: transferID, digest: digest))

    XCTAssertEqual(signature.count, 3309)
    XCTAssertTrue(
      IdentityMoveStage.isValidRetirement(
        signature: signature, publicKey: identity.publicKey,
        transferID: transferID, digest: digest))
    XCTAssertFalse(
      IdentityMoveStage.isValidRetirement(
        signature: signature, publicKey: identity.publicKey,
        transferID: UUID(), digest: digest))
    XCTAssertFalse(
      IdentityMoveStage.isValidRetirement(
        signature: signature, publicKey: identity.publicKey,
        transferID: transferID, digest: Data(repeating: 0, count: 32)))
  }

  func testAClassicalSizedRetirementKeyIsRefused() {
    XCTAssertFalse(
      IdentityMoveStage.isValidRetirement(
        signature: Data(repeating: 1, count: 64), publicKey: Data(repeating: 2, count: 32),
        transferID: UUID(), digest: Data(repeating: 0, count: 32)))
  }
}
