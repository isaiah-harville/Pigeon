import Foundation
import PigeonClientSDK

@MainActor
@Observable
final class RelayPinger {

  enum Ping: Equatable {
    case measuring
    case available(milliseconds: Int, protocolVersion: UInt32)
    case failed(RelayProblem)
  }

  private static let pollInterval: TimeInterval = 20

  private(set) var pings: [URL: Ping] = [:]
  private var task: Task<Void, Never>?

  func start(urls: [URL]) {
    stop()
    guard !urls.isEmpty else { return }
    for url in urls where pings[url] == nil { pings[url] = .measuring }
    task = Task { [weak self] in
      while !Task.isCancelled {
        await self?.pingAll(urls)
        try? await Task.sleep(for: .seconds(Self.pollInterval))
      }
    }
  }

  func stop() {
    task?.cancel()
    task = nil
  }

  private func pingAll(_ urls: [URL]) async {
    await withTaskGroup(of: (URL, Ping).self) { group in
      for url in urls {
        group.addTask { (url, await Self.probe(url)) }
      }
      for await (url, result) in group {
        pings[url] = result
      }
    }
  }

  /// Connects with the TLS that messages use, so a relay that answers here can
  /// carry them. It sends no mailbox identifier and never authenticates, so the
  /// relay learns nothing beyond an anonymous connection.
  nonisolated static func probe(_ url: URL) async -> Ping {
    do {
      let probe = try await probeRelay(url: url.absoluteString)
      return .available(
        milliseconds: Int(probe.milliseconds), protocolVersion: probe.protocol)
    } catch {
      return .failed(RelayProblem(error))
    }
  }
}
