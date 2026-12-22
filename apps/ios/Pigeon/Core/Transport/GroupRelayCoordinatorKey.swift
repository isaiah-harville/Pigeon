import CryptoKit
import Foundation

/// Discovery is anonymous. `pigeon-core` binds the resolved key into the group
/// policy at creation, so later coordinator receipts must match it.
enum GroupRelayCoordinatorKey {
  /// A relay coordinator key is an ML-DSA-65 public key (1,952 bytes).
  static func isValid(_ key: Data) -> Bool {
    (try? MLDSA65.PublicKey(rawRepresentation: key)) != nil
  }

  static func resolve(for relayURL: URL) async throws -> Data {
    guard let endpoint = GroupRelayTransport.endpoint(for: relayURL) else {
      throw RelayError.protocolError
    }
    let request = URLRequest(url: endpoint, timeoutInterval: 15)
    let socket = URLSession.shared.webSocketTask(with: request)
    socket.resume()
    defer { socket.cancel(with: .normalClosure, reason: nil) }

    try await RelaySocket.send(GroupRelayProtocol.hello(), over: socket)
    guard case .compatible(let version, _) = try await receive(over: socket),
      GroupRelayProtocol.versions.contains(version)
    else { throw RelayError.incompatible }
    try await RelaySocket.send(GroupRelayProtocol.coordinatorKey(), over: socket)
    guard case .coordinatorKey(let key) = try await receive(over: socket) else {
      throw RelayError.handshake
    }
    return key
  }

  private static func receive(over socket: URLSessionWebSocketTask) async throws
    -> GroupRelayProtocol.ServerFrame
  {
    GroupRelayProtocol.classify(
      try RelaySocket.object(
        from: await RelaySocket.receive(over: socket), maximumBytes: 64 * 1024))
  }
}
