import Foundation
import PigeonFFI

/// Fetches the Welcome drops the core asks for, before this device is a
/// member of their group. Knowing the locator is the only authorization, so
/// each fetch uses its own short-lived socket and never authenticates.
@MainActor
final class GroupWelcomeFetcher {
  var onFetched: ((_ itemID: String, _ welcome: Data?) -> Bool)?

  private let session: URLSession
  private var fetches: [String: Task<Void, Never>] = [:]

  init(session: URLSession) {
    self.session = session
  }

  func reconcile(_ pending: [PigeonCoreOutboundItem]) {
    let wanted = Dictionary(
      pending.compactMap { item -> (String, PigeonGroupWelcomeFetch)? in
        guard item.kind == .groupWelcomeFetch, let fetch = try? item.welcomeFetch() else {
          return nil
        }
        return (item.id, fetch)
      }
    ) { first, _ in first }
    for (id, task) in fetches where wanted[id] == nil {
      task.cancel()
      fetches[id] = nil
    }
    for (id, fetch) in wanted where fetches[id] == nil {
      fetches[id] = Task { [weak self] in await self?.run(id: id, fetch: fetch) }
    }
  }

  func disconnect() {
    for task in fetches.values { task.cancel() }
    fetches.removeAll()
  }

  private func run(id: String, fetch: PigeonGroupWelcomeFetch) async {
    var backoff = 1.0
    while !Task.isCancelled {
      if let result = try? await Self.fetch(fetch, session: session),
        onFetched?(id, result) == true
      {
        break
      }
      try? await Task.sleep(for: .seconds(backoff))
      backoff = min(backoff * 2, 30)
    }
    fetches[id] = nil
  }

  /// The drop's bytes, or `nil` when the relay no longer has it.
  static func fetch(
    _ fetch: PigeonGroupWelcomeFetch, session: URLSession
  ) async throws -> Data? {
    guard let url = GroupRelayTransport.endpoint(for: fetch.relayURL) else {
      throw RelayError.protocolError
    }
    let socket = session.webSocketTask(with: url)
    socket.maximumMessageSize = GroupRelayProtocol.maximumFrameBytes
    socket.resume()
    defer { socket.cancel(with: .normalClosure, reason: nil) }
    try await RelaySocket.send(GroupRelayProtocol.hello(), over: socket)
    guard case .compatible(let version, _) = try await GroupRelaySocket.receive(over: socket),
      GroupRelayProtocol.versions.contains(version)
    else { throw RelayError.incompatible }
    try await RelaySocket.send(
      GroupRelayProtocol.fetchWelcome(locator: fetch.locator), over: socket)
    switch try await GroupRelaySocket.receive(over: socket) {
    case .welcomeDrop(let locator, let welcome) where locator == fetch.locator:
      return welcome
    case .welcomeMissing(let locator) where locator == fetch.locator:
      return nil
    default:
      throw RelayError.protocolError
    }
  }
}
