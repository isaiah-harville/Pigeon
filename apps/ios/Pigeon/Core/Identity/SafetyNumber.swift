import Foundation
import PigeonClientSDK
import PigeonFFI

/// A 60-digit value (12 groups of 5) that two users compare in person to
/// confirm no man-in-the-middle sits between them. `pigeon-core` derives it
/// from both member ids, so it is identical on both devices regardless of who
/// computes it.
enum SafetyNumber {
  static func compute(localMemberID: Data, remoteMemberID: Data) throws -> String {
    try safetyNumber(localMemberId: localMemberID, remoteMemberId: remoteMemberID)
  }
}
