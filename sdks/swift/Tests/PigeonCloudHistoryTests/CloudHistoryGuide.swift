// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

import CloudKit
import PigeonClientSDK
import PigeonCloudHistory

/// The code of the guide "Keep history in iCloud". It compiles with the tests
/// and is not run, because it needs a real iCloud account.
actor MessageHistory {
  // --8<-- [start:open]
  let client: MessagingClient
  let store: CloudHistoryStore

  init(client: MessagingClient, account: String) throws {
    self.client = client
    store = CloudHistoryStore(container: "iCloud.com.example.messages", account: account)
    try client.useHistory(keys: CloudHistoryKeys(account: account), store: store)
  }
  // --8<-- [end:open]

  // --8<-- [start:sync]
  /// Call it at every launch and return to the foreground, for each push, and
  /// after you sent or drained something.
  func sync() async throws -> HistorySyncState {
    var done = try await client.syncHistory()
    while done.more { done = try await client.syncHistory() }
    return done.state
  }
  // --8<-- [end:sync]

  // --8<-- [start:push]
  /// Once, after `registerForRemoteNotifications`.
  func watch() async throws {
    try await store.watchForChanges()
  }

  /// From `application(_:didReceiveRemoteNotification:)`. Returns `false` for a
  /// push that is not about history.
  func received(_ userInfo: sending [AnyHashable: Any]) async throws -> Bool {
    guard store.isHistoryChange(userInfo) else { return false }
    _ = try await sync()
    return true
  }
  // --8<-- [end:push]

  // --8<-- [start:account]
  /// Runs for as long as the app does.
  func followAccount() async {
    for await _ in NotificationCenter.default.notifications(named: .CKAccountChanged) {
      _ = try? await sync()
    }
  }
  // --8<-- [end:account]

  // --8<-- [start:choice]
  /// The user chose "Upload" for `otherAccount` or `erased`.
  func upload() async throws {
    try await client.restartHistoryStore()
    _ = try await sync()
  }

  /// The user chose "Delete here too" for `erased`.
  func deleteHere() async throws {
    try client.deleteAllHistory()
    try await client.restartHistoryStore()
    _ = try await sync()
  }
  // --8<-- [end:choice]

  // --8<-- [start:stop]
  /// The user turned iCloud history off, and maybe asked to delete the copy
  /// there. Their messages stay on this device.
  func stop(andDeleteFromICloud deletes: Bool) async throws {
    if deletes { try await client.emptyHistoryStore() }
    try client.useHistory(option: .thisDevice)
  }
  // --8<-- [end:stop]
}

// --8<-- [start:state]
/// What to tell the user, or `nil` when there is nothing to do.
func notice(for state: HistorySyncState) -> String? {
  switch state {
  case .current, .locked, .busy, .unavailable:
    nil
  case .waitingForKeys:
    "Turn on Passwords & Keychain in iCloud settings to see your old messages here."
  case .signedOut:
    "Sign in to iCloud to share messages between your devices."
  case .otherAccount:
    "You signed in to another Apple Account. Upload your messages to it?"
  case .erased:
    "Your messages were deleted from iCloud. Upload them again, or delete them here too?"
  case .full:
    "Your iCloud storage is full. New messages stay on this device."
  }
}
// --8<-- [end:state]
