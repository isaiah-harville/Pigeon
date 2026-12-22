import Foundation
import PigeonClientSDK
import PigeonFFI

extension TransportMessageDisposition {
  /// Decides whether a pairwise message the core refused may be deleted from
  /// the relay, by `pigeon_client::route`'s table. A failure about the message
  /// itself gives the same answer on every redelivery, so the copy is
  /// consumed; retrying would let anyone holding our public key fill the
  /// mailbox. A failure of this device, including any error that is not the
  /// core's, keeps the copy for a clean retry.
  init(pairwiseFailure error: any Error) {
    guard let error = error as? PigeonError,
      pairwiseFailureDisposition(error: error) == .consumed
    else {
      self = .retryAfterRestart
      return
    }
    self = .consumed
  }
}
