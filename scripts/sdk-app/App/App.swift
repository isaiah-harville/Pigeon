import PigeonClientSDK
import PigeonCloudHistory
import SwiftUI

@main
struct ScratchApp: App {
  private let directory = URL.applicationSupportDirectory.appending(path: "pigeon")
  private let history = CloudHistoryStore(container: "iCloud.example", account: "ada")

  var body: some Scene {
    WindowGroup {
      Text(messagingIdentityExists(storageDir: directory.path()) ? "Open" : "Create")
        .task { try? await history.watchForChanges() }
    }
  }
}
