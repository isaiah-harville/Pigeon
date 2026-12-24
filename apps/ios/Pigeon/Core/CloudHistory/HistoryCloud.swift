import CloudKit
import Foundation
import PigeonClientSDK
import PigeonCloudHistory

/// The place that keeps sealed history for the user's other devices.
nonisolated struct HistoryCloud: Sendable {
  let keys: any HistoryKeyStore
  let store: any HistoryStore
  /// Asks for a silent push when another device changes the history.
  let watch: @Sendable () async throws -> Void
  let isChange: @Sendable ([AnyHashable: Any]) -> Bool

  static let accountChanged = Notification.Name.CKAccountChanged

  /// Nil in a build without the iCloud entitlement, where CloudKit ends the app.
  static let ofThisBuild: HistoryCloud? = {
    guard let container = Bundle.main.object(forInfoDictionaryKey: "PigeonHistoryContainer"),
      let container = container as? String
    else { return nil }
    return HistoryCloud(container: container)
  }()
}

nonisolated extension HistoryCloud {
  /// Gives the client this store, until the gate is closed.
  func open(for client: MessagingClient) throws -> HistoryGate {
    let gate = HistoryGate(store)
    try client.useHistory(keys: keys, store: gate)
    return gate
  }
}

nonisolated extension HistoryCloud {
  /// Every phone has an identity of its own, so they meet under one fixed name.
  private static let account = "pigeon"

  private init(container: String) {
    let store = CloudHistoryStore(container: container, account: Self.account)
    self.init(
      keys: CloudHistoryKeys(account: Self.account), store: store,
      watch: { try await store.watchForChanges() },
      isChange: { store.isHistoryChange($0) })
  }
}
