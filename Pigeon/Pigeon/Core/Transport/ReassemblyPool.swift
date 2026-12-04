//  Each `Reassembler` holds at most 64 messages of 256 KiB. The pool also caps
//  source count and total retained fragment payload.

import Foundation
import PigeonFFI

struct ReassemblyPool {

  /// Above the number of simultaneous BLE links CoreBluetooth maintains.
  static let maxSources = 16
  static let maxPendingBytes: UInt64 = 4 * 1024 * 1024

  private var reassemblers: [UUID: Reassembler] = [:]
  private var order: [UUID] = []

  var count: Int { reassemblers.count }
  var pendingBytes: UInt64 { reassemblers.values.reduce(0) { $0 + $1.pendingBytes() } }

  mutating func ingest(_ fragment: Fragment, from source: UUID) throws -> Data? {
    let message = try reassembler(for: source).ingest(fragment)
    while pendingBytes > Self.maxPendingBytes, let oldest = order.first {
      drop(oldest)
    }
    return message
  }

  mutating func reassembler(for source: UUID) -> Reassembler {
    order.removeAll { $0 == source }
    order.append(source)
    if let existing = reassemblers[source] { return existing }
    let made = Reassembler()
    reassemblers[source] = made
    while order.count > Self.maxSources {
      reassemblers[order.removeFirst()] = nil
    }
    return made
  }

  mutating func drop(_ source: UUID) {
    reassemblers[source] = nil
    order.removeAll { $0 == source }
  }

  func tracks(_ source: UUID) -> Bool {
    reassemblers[source] != nil
  }
}
