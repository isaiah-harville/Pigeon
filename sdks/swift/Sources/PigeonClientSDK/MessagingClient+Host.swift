// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import Foundation

extension MessagingClient {
  /// Updates from the relay connections, from this call on, starting with
  /// `.eventsReady` for events already pending. Each stream gets every
  /// update. It ends when the task iterating it is cancelled or the client is
  /// closed, and it does not keep the client alive.
  public var updates: AsyncStream<ClientUpdate> {
    let listener = listen()
    return AsyncStream(
      unfolding: { await listener.nextUpdate() },
      onCancel: { listener.cancel() })
  }

  /// Hands every pending event to `record` and acknowledges it once
  /// `record` returns. If `record` throws, that event stays pending and
  /// comes back, with the same id, on the next drain.
  public func drainEvents(_ record: (Event) throws -> Void) throws {
    while let event = try nextEvent() {
      try record(event)
      try ack(id: event.id)
    }
  }
}

extension AttachmentTransfer {
  /// How much is done, until the transfer ends. A slow reader gets the newest
  /// count only. Read it from one task.
  public var progress: AsyncStream<TransferProgress> {
    AsyncStream { await self.nextProgress() }
  }
}

/// A host's account system that maps its account ids to Pigeon contact
/// cards. Contacts it vouches for message directly and show as vouched by
/// `name` until the user compares safety numbers (ADR 0008).
public protocol KeyDirectory: Sendable {
  /// What users call this directory, shown as "vouched by <name>".
  var name: String { get }
  /// The encoded contact card the directory holds for `account`.
  func card(forAccount account: String) async throws -> Data
}

extension MessagingClient {
  /// Looks `account` up in `directory` and adds the card it returns as a
  /// vouched contact.
  public func addContact(account: String, from directory: some KeyDirectory) async throws
    -> Contact
  {
    let card = try await directory.card(forAccount: account)
    return try addVouchedContact(card: card, directory: directory.name, account: account)
  }
}
