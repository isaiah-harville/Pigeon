import Foundation
import PigeonClientSDK

/// The SHA-384 name of a person's root key, which history and views name
/// people by.
nonisolated enum MemberID {
  /// An ML-DSA-65 public key.
  private static let rootKeyBytes = 1_952

  static func of(rootKey: Data) -> Data? {
    try? memberId(rootPublicKey: rootKey)
  }

  /// History written up to 2.5 named group members by root key.
  static func migrated(_ stored: Data) -> Data {
    guard stored.count == rootKeyBytes else { return stored }
    return of(rootKey: stored) ?? stored
  }
}
