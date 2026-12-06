import Foundation

enum GroupRelaySocket {
  static func receive(over socket: URLSessionWebSocketTask) async throws
    -> GroupRelayProtocol.ServerFrame
  {
    try decode(await RelaySocket.receive(over: socket))
  }

  /// The next handshake frame from `receive`. A `wake` is skipped, since the
  /// first fetch after authentication reads everything anyway, and so is a
  /// `signal`, which can reach a session before its `ok`.
  static func handshakeFrame(
    _ receive: () async throws -> GroupRelayProtocol.ServerFrame
  ) async rethrows -> GroupRelayProtocol.ServerFrame {
    while true {
      switch try await receive() {
      case .wake, .signal: continue
      case let frame: return frame
      }
    }
  }

  static func decode(_ data: Data) throws -> GroupRelayProtocol.ServerFrame {
    let frame = GroupRelayProtocol.classify(
      try RelaySocket.object(from: data, maximumBytes: GroupRelayProtocol.maximumFrameBytes))
    guard frame != .ignored else { throw RelayError.protocolError }
    return frame
  }
}
