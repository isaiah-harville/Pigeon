import Foundation

enum RelaySocket {
  static func send(_ data: Data, over socket: URLSessionWebSocketTask) async throws {
    guard let text = String(data: data, encoding: .utf8) else { throw RelayError.protocolError }
    try await socket.send(.string(text))
  }

  static func receive(over socket: URLSessionWebSocketTask) async throws -> Data {
    try data(of: await socket.receive())
  }

  static func data(of message: URLSessionWebSocketTask.Message) throws -> Data {
    switch message {
    case .string(let text): Data(text.utf8)
    case .data(let bytes): bytes
    @unknown default: throw RelayError.protocolError
    }
  }

  static func object(from data: Data, maximumBytes: Int) throws -> [String: Any] {
    guard data.count <= maximumBytes,
      let object = try JSONSerialization.jsonObject(with: data) as? [String: Any]
    else { throw RelayError.protocolError }
    return object
  }
}
