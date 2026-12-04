//  Admits inbound Multipeer frames before they are copied onto the main actor.
//  Any nearby device can join the local session, so nothing here is
//  authenticated: a frame larger than one mesh message is dropped, and each
//  peer may have only a bounded number of bytes and frames waiting for the
//  main actor. Frames are never inspected or logged.

import Foundation
import MultipeerConnectivity
import PigeonFFI

nonisolated struct MultipeerInboundBudget {
  static let maxFramesInFlightPerPeer = 64

  let maxFrameBytes: Int
  let maxBytesInFlightPerPeer: Int
  private var inFlight: [String: (frames: Int, bytes: Int)] = [:]

  /// One frame is at most one mesh message. Every peer of a full session
  /// together holds at most the mesh's reassembly budget.
  static func meshBounded() -> MultipeerInboundBudget {
    let limits = meshLimits()
    return MultipeerInboundBudget(
      maxFrameBytes: Int(limits.maxMessageBytes),
      maxBytesInFlightPerPeer: Int(limits.maxPendingBytes) / kMCSessionMaximumNumberOfPeers)
  }

  init(maxFrameBytes: Int, maxBytesInFlightPerPeer: Int) {
    self.maxFrameBytes = maxFrameBytes
    self.maxBytesInFlightPerPeer = maxBytesInFlightPerPeer
  }

  mutating func admit(byteCount: Int, from peer: String) -> Bool {
    let current = inFlight[peer] ?? (frames: 0, bytes: 0)
    guard byteCount <= maxFrameBytes,
      current.frames < Self.maxFramesInFlightPerPeer,
      current.bytes + byteCount <= maxBytesInFlightPerPeer
    else { return false }
    inFlight[peer] = (current.frames + 1, current.bytes + byteCount)
    return true
  }

  mutating func release(byteCount: Int, from peer: String) {
    guard let current = inFlight[peer] else { return }
    let frames = current.frames - 1
    inFlight[peer] = frames > 0 ? (frames, current.bytes - byteCount) : nil
  }
}
