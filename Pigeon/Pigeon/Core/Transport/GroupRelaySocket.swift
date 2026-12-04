import Foundation

enum GroupRelaySocket {
  static func receive(over socket: URLSessionWebSocketTask) async throws
    -> GroupRelayProtocol.ServerFrame
  {
    try decode(await RelaySocket.receive(over: socket))
  }

  static func decode(_ data: Data) throws -> GroupRelayProtocol.ServerFrame {
    let frame = GroupRelayProtocol.classify(
      try RelaySocket.object(from: data, maximumBytes: GroupRelayProtocol.maximumFrameBytes))
    guard frame != .ignored else { throw RelayError.protocolError }
    return frame
  }
}
