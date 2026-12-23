// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation
import PigeonClientSDK
import XCTest

/// A test host around one SDK client: its storage directory, the events it
/// recorded (deduplicated by id, acknowledged after recording), and the
/// status lines its relay connections reported.
final class Host: @unchecked Sendable {
  static let deadline: Duration = .seconds(30)

  let name: String
  let client: MessagingClient
  private let lock = NSLock()
  private var recorded: [Event] = []
  private var unclaimed: [EventBody] = []
  private var statuses: [String] = []
  private var listener: Task<Void, Never>?

  init(name: String, client: MessagingClient) {
    self.name = name
    self.client = client
  }

  convenience init(name: String, home: URL, relays: [String], relayCA: String? = nil) throws {
    self.init(
      name: name,
      client: try MessagingClient.create(
        config: MessagingConfig(
          storageDir: home.appendingPathComponent(name).path,
          passphrase: "pigeon SDK test passphrase",
          relayCaFile: relayCA),
        name: name,
        relays: relays))
  }

  deinit {
    listener?.cancel()
    client.close()
  }

  var memberId: String { client.memberId() }

  /// Starts the relay connections and waits until the relay authenticated
  /// this client's mailbox.
  func goOnline() async throws {
    let updates = client.updates
    try client.start()
    listener = Task { [weak self] in
      for await update in updates {
        guard let self else { return }
        if case .status(let message) = update { self.locked { self.statuses.append(message) } }
      }
    }
    try await waitUntil("its mailbox subscription") {
      self.locked { self.statuses.contains { $0.hasPrefix("receiving on") } }
    }
  }

  /// Waits for an event the host has not seen before, recording and
  /// acknowledging every event on the way, and returns how long it took.
  @discardableResult
  func expect(
    _ what: String, within deadline: Duration = Host.deadline,
    _ matches: @escaping @Sendable (EventBody) -> Bool
  ) async throws -> Duration {
    let started = ContinuousClock.now
    try await waitUntil(what, within: deadline) {
      try self.drain()
      return self.locked {
        guard let index = self.unclaimed.firstIndex(where: matches) else { return false }
        self.unclaimed.remove(at: index)
        return true
      }
    }
    return started.duration(to: .now)
  }

  /// How many recorded events match, after recording what is pending.
  func recordedCount(_ matches: (EventBody) -> Bool) throws -> Int {
    try drain()
    return locked { recorded.filter { matches($0.body) }.count }
  }

  func waitUntil(
    _ what: String, within deadline: Duration = Host.deadline,
    _ condition: @escaping @Sendable () throws -> Bool
  ) async throws {
    let started = ContinuousClock.now
    while try !condition() {
      if started.duration(to: .now) > deadline {
        let statuses = locked { self.statuses }
        XCTFail("\(name): \(what) did not happen within \(deadline); statuses: \(statuses)")
        throw CancellationError()
      }
      try await Task.sleep(for: .milliseconds(20))
    }
  }

  private func drain() throws {
    try client.drainEvents { event in
      locked {
        guard !recorded.contains(where: { $0.id == event.id }) else { return }
        recorded.append(event)
        unclaimed.append(event.body)
      }
    }
  }

  private func locked<T>(_ body: () throws -> T) rethrows -> T {
    lock.lock()
    defer { lock.unlock() }
    return try body()
  }
}

func temporaryHome() throws -> URL {
  let home = FileManager.default.temporaryDirectory
    .appendingPathComponent("pigeon-sdk-tests-\(UUID().uuidString)")
  try FileManager.default.createDirectory(at: home, withIntermediateDirectories: true)
  return home
}
