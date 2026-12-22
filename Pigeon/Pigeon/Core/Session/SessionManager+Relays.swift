import Foundation
import PigeonFFI

/// Every relay connection that carries core effects opens and closes here, so
/// none can stay open while the user has Connectivity off, a move has frozen
/// this phone, or a failed save has paused messaging.
extension SessionManager {
  private var mayUseRelays: Bool {
    ConnectivitySettings.isEnabled && isUnlocked && isPersistenceHealthy && !isIdentityMoveFrozen
  }

  func reconfigureRelays(snapshot: PigeonCoreSnapshot) {
    guard mayUseRelays else {
      disconnectRelays()
      return
    }
    groupRelay.reconfigure(snapshot: snapshot)
    reconfigureGroupInviteRelay(snapshot: snapshot)
    reconfigurePairwiseRelay(snapshot: snapshot)
  }

  func reconfigurePairwiseRelay(snapshot: PigeonCoreSnapshot) {
    guard mayUseRelays else {
      disconnectRelays()
      return
    }
    if relay != nil { pairwiseRelay.reconfigure(snapshot: snapshot) }
  }

  func disconnectRelays() {
    groupRelay.disconnect()
    groupInviteRelay.disconnect()
    pairwiseRelay.disconnect()
  }

  func applyConnectivity() {
    let allowed = ConnectivitySettings.isEnabled && !isIdentityMoveFrozen
    mesh.setConnectivityEnabled(allowed)
    guard allowed else {
      disconnectRelays()
      attachmentTransfers.cancelAll()
      return
    }
    if let snapshot = try? coreClient?.stateSnapshot() { reconfigureRelays(snapshot: snapshot) }
  }
}
