import Foundation
import PigeonClientSDK
import PigeonFFI

/// One short-lived `/blob/ws` socket. Storing a blob needs no session, and a
/// fetch needs only the locator, so each transfer negotiates its own link and
/// never authenticates on it.
nonisolated final class BlobRelayLink {
  enum PutOutcome: Equatable {
    case stored
    /// The relay refused the blob (`rejected`, `at_capacity`, or
    /// `unauthorized`); another relay may take it.
    case refused(String)
  }

  private let socket: URLSessionWebSocketTask

  private init(socket: URLSessionWebSocketTask) {
    self.socket = socket
  }

  static func open(relayURL: String, session: URLSession) async throws -> BlobRelayLink {
    guard let endpoint = BlobRelayProtocol.endpoint(for: relayURL) else {
      throw RelayError.protocolError
    }
    let socket = session.webSocketTask(with: endpoint)
    socket.maximumMessageSize = Int(attachmentLimits().maxBlobBytes) + 1024
    socket.resume()
    let link = BlobRelayLink(socket: socket)
    do {
      try await link.sendText(BlobRelayProtocol.hello())
      guard case .compatible(BlobRelayProtocol.version) = try await link.reply() else {
        throw RelayError.incompatible
      }
    } catch {
      link.close()
      throw error
    }
    return link
  }

  func putMailbox(locator: Data, recipient: Data, blob: Data) async throws -> PutOutcome {
    try await put(
      BlobRelayProtocol.putMailbox(locator: locator, recipient: recipient, size: blob.count),
      locator: locator, blob: blob)
  }

  func putGroup(
    locator: Data, authorization: BlobPutAuthorizationView, readers: UInt32, blob: Data
  ) async throws -> PutOutcome {
    try await put(
      BlobRelayProtocol.putGroup(
        locator: locator, authorization: authorization, readers: readers, size: blob.count),
      locator: locator, blob: blob)
  }

  /// The blob, or `nil` when the relay no longer has it.
  func get(locator: Data) async throws -> Data? {
    try await sendText(BlobRelayProtocol.get(locator: locator))
    switch try await reply() {
    case .blob(let named, let size) where named == locator:
      let blob = try await binary()
      guard blob.count == size else { throw RelayError.protocolError }
      return blob
    case .missing(let named) where named == locator:
      return nil
    default:
      throw RelayError.protocolError
    }
  }

  func close() {
    socket.cancel(with: .normalClosure, reason: nil)
  }

  private func put(_ frame: Data, locator: Data, blob: Data) async throws -> PutOutcome {
    try await sendText(frame)
    try await socket.send(.data(blob))
    switch try await reply() {
    case .stored(let named) where named == locator:
      return .stored
    case .error(_, let reason) where reason != "protocol":
      return .refused(reason)
    default:
      throw RelayError.protocolError
    }
  }

  private func sendText(_ frame: Data) async throws {
    guard let text = String(bytes: frame, encoding: .utf8) else { throw RelayError.protocolError }
    try await socket.send(.string(text))
  }

  private func reply() async throws -> BlobRelayProtocol.Reply {
    guard case .string(let text) = try await socket.receive() else {
      throw RelayError.protocolError
    }
    return try BlobRelayProtocol.parse(Data(text.utf8))
  }

  private func binary() async throws -> Data {
    guard case .data(let bytes) = try await socket.receive() else {
      throw RelayError.protocolError
    }
    return bytes
  }
}
