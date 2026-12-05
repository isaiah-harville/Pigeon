import CryptoKit
import Foundation
import PigeonFFI

@testable import Pigeon

/// The relay coordinator as a test plays it. Like pigeon-relay, it orders
/// each distinct candidate once, answers a resubmission with the receipt it
/// already signed, and serves its log to coordinator fetches.
final class TestCoordinator {
  private let key: MLDSA65.PrivateKey
  private(set) var log: [GroupRelayProtocol.CoordinatorCandidate] = []

  init() throws {
    key = try MLDSA65.PrivateKey()
  }

  var publicKey: Data { key.publicKey.rawRepresentation }

  func order(
    _ submission: PigeonGroupCoordinatorSubmission
  ) throws -> GroupRelayProtocol.CoordinatorReceipt {
    if let existing = log.first(where: { $0.candidate == submission.candidate }) {
      return existing.receipt
    }
    let sequence = UInt64(log.count + 1)
    let prior = log.last.map { Self.hash(of: $0.receipt) } ?? Data(repeating: 0, count: 32)
    let entryHash = Data(SHA256.hash(data: submission.candidate))
    let transcript = Self.transcript(
      coordinationID: submission.coordinationID, sequence: sequence, prior: prior,
      claimedBaseEpoch: submission.claimedBaseEpoch, entryHash: entryHash)
    let receipt = GroupRelayProtocol.CoordinatorReceipt(
      coordinationID: submission.coordinationID, sequence: sequence, priorReceiptHash: prior,
      claimedBaseEpoch: submission.claimedBaseEpoch, entryHash: entryHash,
      signature: try key.signature(for: transcript))
    log.append(.init(receipt: receipt, candidate: submission.candidate, timestamp: 1))
    return receipt
  }

  func candidates(after sequence: UInt64) -> [GroupRelayProtocol.CoordinatorCandidate] {
    log.filter { $0.receipt.sequence > sequence }
  }

  private static func hash(of receipt: GroupRelayProtocol.CoordinatorReceipt) -> Data {
    var data = transcript(
      coordinationID: receipt.coordinationID, sequence: receipt.sequence,
      prior: receipt.priorReceiptHash, claimedBaseEpoch: receipt.claimedBaseEpoch,
      entryHash: receipt.entryHash)
    data.append(receipt.signature)
    return Data(SHA256.hash(data: data))
  }

  private static func transcript(
    coordinationID: Data, sequence: UInt64, prior: Data, claimedBaseEpoch: UInt64,
    entryHash: Data
  ) -> Data {
    var transcript = Data("pigeon.relay.coordinator.receipt.v1".utf8)
    transcript.append(coordinationID)
    var sequence = sequence.bigEndian
    withUnsafeBytes(of: &sequence) { transcript.append(contentsOf: $0) }
    transcript.append(prior)
    var epoch = claimedBaseEpoch.bigEndian
    withUnsafeBytes(of: &epoch) { transcript.append(contentsOf: $0) }
    transcript.append(entryHash)
    return transcript
  }
}
