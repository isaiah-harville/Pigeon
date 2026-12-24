// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation

/// A place that keeps sealed history for all of a user's devices, such as
/// `CloudHistoryStore`. It sees no plaintext, and the client does not trust
/// it: what it changes does not open.
///
/// Throw a `HistoryStoreError`, so that `syncHistory` can say what happened. A
/// call is cancelled after two minutes, or when the client closes.
public protocol HistoryStore: Sendable {
  /// Names whose store this is, such as an account, the same way each time.
  /// When it changes, the client stops until `restartHistoryStore`.
  func owner() async throws -> Data
  /// Makes a store that throws `Erased` usable again, empty. Any other store
  /// stays as it is.
  func restore() async throws
  /// Files each entry under its name, replacing one already there. Returns once
  /// every one of them is stored.
  func put(entries: [HistoryEntry]) async throws
  /// Deletes the named entries. A name that is not there is ignored.
  func remove(names: [Data]) async throws
  /// What was put after the cursor `since`, or everything without one. An entry
  /// may be given again, in any order. Removals are not reported. A store that
  /// no longer knows `since` starts over.
  func changes(since: Data?) async throws -> HistoryChanges
  /// Files one sealed piece of an attachment, a little over 1 MiB at most.
  func putMedia(id: Data, sealed: Data) async throws
  func media(id: Data) async throws -> Data?
  func removeMedia(ids: [Data]) async throws
  /// Deletes every entry and all media, and leaves the recovery copies.
  func clear() async throws

  /// Every recovery copy, all of them each time. The client uses these three
  /// only for a user with a recovery key. Keep copies for as long as entries:
  /// without one, a recovery key opens nothing.
  func recoveryCopies() async throws -> [RecoveryCopy]
  /// Files a copy under its name, replacing one already there. Returns once it
  /// is stored.
  func putRecoveryCopy(_ copy: RecoveryCopy) async throws
  /// Deletes the named copies. A name that is not there is ignored.
  func removeRecoveryCopies(names: [Data]) async throws
}

/// For a store of an app that offers no recovery key.
extension HistoryStore {
  public func recoveryCopies() throws -> [RecoveryCopy] { throw noRecoveryCopies }
  public func putRecoveryCopy(_: RecoveryCopy) throws { throw noRecoveryCopies }
  public func removeRecoveryCopies(names _: [Data]) throws { throw noRecoveryCopies }

  private var noRecoveryCopies: HistoryStoreError {
    .Unavailable(
      message: "it keeps no recovery copies; implement the store's three methods for them")
  }
}

extension MessagingClient {
  /// Keeps message history on this device, and sealed in `store` for the user's
  /// other devices. Call it each time you open the client, before you read
  /// events, and then `syncHistory`.
  public func useHistory(keys: any HistoryKeyStore, store: any HistoryStore) throws {
    try useSharedHistory(keys: keys, store: HistoryRequests(store: store))
  }

  /// Keeps message history on this device, and a backup in `store` that only a
  /// recovery key opens, for an app whose devices share no keys. Nothing is sent
  /// before `confirmRecoveryKey` or `restoreHistory`.
  public func useHistory(backupIn store: any HistoryStore) throws {
    try useBackedUpHistory(store: HistoryRequests(store: store))
  }
}

/// Runs the client's requests as calls of a `HistoryStore`.
private final class HistoryRequests: HistoryStoreHandler {
  private let store: any HistoryStore

  init(store: any HistoryStore) { self.store = store }

  func begin(request: HistoryStoreRequest) {
    let work = Task {
      do {
        request.answer(answer: try await serve(request.call()))
      } catch let error as HistoryStoreError {
        request.fail(error: error)
      } catch {
        request.fail(error: .Unavailable(message: error.localizedDescription))
      }
    }
    Task {
      await request.abandoned()
      work.cancel()
    }
  }

  private func serve(_ call: HistoryStoreCall) async throws -> HistoryStoreAnswer {
    switch call {
    case .owner: return .owner(owner: try await store.owner())
    case .changes(let since): return .changes(changes: try await store.changes(since: since))
    case .media(let id): return .media(sealed: try await store.media(id: id))
    case .restore: try await store.restore()
    case .put(let entries): try await store.put(entries: entries)
    case .remove(let names): try await store.remove(names: names)
    case .putMedia(let id, let sealed): try await store.putMedia(id: id, sealed: sealed)
    case .removeMedia(let ids): try await store.removeMedia(ids: ids)
    case .clear: try await store.clear()
    case .recoveryCopies: return .recoveryCopies(copies: try await store.recoveryCopies())
    case .putRecoveryCopy(let copy): try await store.putRecoveryCopy(copy)
    case .removeRecoveryCopies(let names): try await store.removeRecoveryCopies(names: names)
    }
    return .done
  }
}
