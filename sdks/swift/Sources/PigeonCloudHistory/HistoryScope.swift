// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import CryptoKit
import Foundation

/// Names one app account's history in iCloud without writing the account down.
enum HistoryScope {
  private static let domain = "pigeon.history-scope.v1"

  static func tag(of account: String) -> String {
    Data(SHA256.hash(data: Data((domain + account).utf8)).prefix(16)).hex
  }
}

extension Data {
  var hex: String { map { String(format: "%02x", $0) }.joined() }

  init?(hex: some StringProtocol) {
    guard hex.count.isMultiple(of: 2), hex.utf8.allSatisfy("0123456789abcdef".utf8.contains) else {
      return nil
    }
    var bytes = Data(capacity: hex.count / 2)
    var rest = hex[...]
    while !rest.isEmpty {
      guard let byte = UInt8(rest.prefix(2), radix: 16) else { return nil }
      bytes.append(byte)
      rest = rest.dropFirst(2)
    }
    self = bytes
  }
}
