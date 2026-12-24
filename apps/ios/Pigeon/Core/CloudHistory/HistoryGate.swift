import Foundation
import PigeonClientSDK
import Synchronization

/// Passes requests on to a store until it is closed. A sync that is under way
/// when the user turns syncing off then sends nothing more.
nonisolated final class HistoryGate: HistoryStore {
  private struct State {
    var isOpen = true
    var refusal: HistoryStoreError?
  }

  private let store: any HistoryStore
  private let state = Mutex(State())

  init(_ store: any HistoryStore) { self.store = store }

  /// What the store last refused with.
  var refusal: HistoryStoreError? { state.withLock(\.refusal) }

  func forgetRefusal() { state.withLock { $0.refusal = nil } }

  func close() { state.withLock { $0.isOpen = false } }

  private func pass<Answer: Sendable>(
    _ request: (any HistoryStore) async throws -> Answer
  ) async throws -> Answer {
    guard state.withLock(\.isOpen) else {
      throw HistoryStoreError.Unavailable(message: "this phone stopped syncing")
    }
    do {
      return try await request(store)
    } catch let error as HistoryStoreError {
      state.withLock { $0.refusal = error }
      throw error
    }
  }

  func owner() async throws -> Data { try await pass { try await $0.owner() } }
  func restore() async throws { try await pass { try await $0.restore() } }
  func put(entries: [HistoryEntry]) async throws {
    try await pass { try await $0.put(entries: entries) }
  }
  func remove(names: [Data]) async throws { try await pass { try await $0.remove(names: names) } }
  func changes(since: Data?) async throws -> HistoryChanges {
    try await pass { try await $0.changes(since: since) }
  }
  func putMedia(id: Data, sealed: Data) async throws {
    try await pass { try await $0.putMedia(id: id, sealed: sealed) }
  }
  func media(id: Data) async throws -> Data? { try await pass { try await $0.media(id: id) } }
  func removeMedia(ids: [Data]) async throws {
    try await pass { try await $0.removeMedia(ids: ids) }
  }
  func clear() async throws { try await pass { try await $0.clear() } }
  func recoveryCopies() async throws -> [RecoveryCopy] {
    try await pass { try await $0.recoveryCopies() }
  }
  func putRecoveryCopy(_ copy: RecoveryCopy) async throws {
    try await pass { try await $0.putRecoveryCopy(copy) }
  }
  func removeRecoveryCopies(names: [Data]) async throws {
    try await pass { try await $0.removeRecoveryCopies(names: names) }
  }
}
