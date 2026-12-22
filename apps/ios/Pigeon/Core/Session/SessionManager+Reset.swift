import Foundation
import PigeonClientSDK

/// Ending this phone's messaging for good: Clean Slate and a finished move.
extension SessionManager {
  private static let pushRemovalBudgetMilliseconds: UInt32 = 5_000

  /// Asks relays to forget this phone's push token, then closes the engine so
  /// nothing writes to the files that are about to go.
  func endEngineForReset() async {
    _ = try? await engine?.unregisterPush(budgetMs: Self.pushRemovalBudgetMilliseconds)
    connections?.want(EngineConnections.Wanted(isOn: false, relays: AppState.usable(relayURLs)))
    await connections?.settle()
    releaseEngine()
  }

  func eraseEverything() -> Bool {
    var spoolErased = true
    do { try background?.erase() } catch { spoolErased = false }
    return persistence.wipeAll() && spoolErased
  }
}
