// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import CloudKit
import Foundation
import PigeonClientSDK

/// What the store does about an iCloud error.
enum CloudFailure: Error {
  /// Nobody made the zone yet, or the app itself deleted it.
  case noZone
  /// The user deleted the zone in the system's settings.
  case erased
  /// The user reset their encrypted data, which lost what was in the zone.
  case reset
  case tokenExpired
  case tooLarge
  case unknownItem
  /// Another record of the request failed, not this one.
  case batchFailed
  case other(HistoryStoreError)

  init(_ error: any Error) {
    if let failure = error as? Self {
      self = failure
    } else if let error = error as? HistoryStoreError {
      self = .other(error)
    } else if let error = error as? CKError {
      self = Self.of(error)
    } else {
      self = .other(.Unavailable(message: error.localizedDescription))
    }
  }

  /// CloudKit can ask for a pause with any code, so that is read first.
  private static func of(_ error: CKError) -> Self {
    if let seconds = error.retryAfterSeconds { return .busy(seconds) }
    switch error.code {
    case .zoneNotFound:
      let reset = error.userInfo[CKErrorUserDidResetEncryptedDataKey] as? NSNumber
      return reset?.boolValue == true ? .reset : .noZone
    case .userDeletedZone: return .erased
    case .changeTokenExpired: return .tokenExpired
    case .limitExceeded: return .tooLarge
    case .unknownItem: return .unknownItem
    case .batchRequestFailed: return .batchFailed
    case .quotaExceeded: return .other(.Full)
    case .notAuthenticated: return .other(.SignedOut)
    case .requestRateLimited, .zoneBusy, .serviceUnavailable: return .busy(defaultPause)
    case .partialFailure:
      let first = error.partialErrorsByItemID?.values.map(Self.init).max { $0.weight < $1.weight }
      return first ?? .other(.Unavailable(message: error.localizedDescription))
    default: return .other(.Unavailable(message: error.localizedDescription))
    }
  }

  private static let defaultPause: TimeInterval = 30
  private static let longestPause: TimeInterval = 24 * 60 * 60

  private static func busy(_ seconds: TimeInterval) -> Self {
    .other(.Busy(retryAfterMs: UInt64(min(max(1, seconds), longestPause) * 1000)))
  }

  /// Which of several failures says most about what to do.
  var weight: Int {
    switch self {
    case .erased, .reset: 6
    case .noZone: 5
    case .other(.SignedOut): 4
    case .other(.Full): 3
    case .other(.Busy): 2
    case .other, .tokenExpired, .tooLarge: 1
    case .unknownItem, .batchFailed: 0
    }
  }

  /// What the client is told.
  var storeError: HistoryStoreError {
    switch self {
    case .other(let error): error
    case .erased, .reset: .Erased
    case .noZone: .Unavailable(message: "iCloud has no place for the history yet")
    case .tokenExpired: .Unavailable(message: "iCloud lost track of what this device read")
    case .tooLarge: .Unavailable(message: "iCloud refused an entry as too large")
    case .unknownItem: .Unavailable(message: "iCloud does not have this item")
    case .batchFailed: .Unavailable(message: "iCloud did not take the request")
    }
  }
}
