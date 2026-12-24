import CryptoKit
import Foundation

#if os(iOS)
  import UIKit
#endif

@MainActor
enum StartupBootstrap {
  static func loadServices() -> StartupResult {
    loadServices(allowFirstLaunch: false)
  }

  static func loadServices(allowFirstLaunch: Bool) -> StartupResult {
    #if os(iOS)
      let protectedDataAvailable = UIApplication.shared.isProtectedDataAvailable
    #else
      let protectedDataAvailable = true
    #endif

    do {
      try resumeCleanSlateIfNeeded()
    } catch {
      return StartupResult(
        services: nil,
        errorMessage: "Pigeon could not finish the pending Clean Slate reset.")
    }
    if let moveResult = recoverPendingMove(protectedDataAvailable: protectedDataAvailable) {
      return moveResult
    }
    if let installationResult = checkInstallation(
      protectedDataAvailable: protectedDataAvailable,
      allowFirstLaunch: allowFirstLaunch
    ) {
      return installationResult
    }

    return createServices(protectedDataAvailable: protectedDataAvailable)
  }

  private static func recoverPendingMove(protectedDataAvailable: Bool) -> StartupResult? {
    do {
      let stage = try IdentityMoveStage()
      guard stage.isPending else { return nil }
      guard protectedDataAvailable else { return waitingForUnlock() }
      if try stage.isClassical() { return nil }
      if try stage.hasRetirementReceipt() {
        try stage.activate()
        return nil
      }
      return StartupResult(
        services: nil,
        errorMessage: "A device move is staged. Reconnect both phones to finish it.",
        gate: .stagedMove)
    } catch {
      return StartupResult(
        services: nil,
        errorMessage: "Pigeon could not recover the staged device move. Unlock and reopen Pigeon.")
    }
  }

  private static func checkInstallation(
    protectedDataAvailable: Bool, allowFirstLaunch: Bool
  ) -> StartupResult? {
    let hasContainerEvidence = IdentityManager.hasContainerEvidence
    guard protectedDataAvailable else {
      return hasContainerEvidence ? nil : waitingForUnlock()
    }
    do {
      let installationState = StartupPolicy.installationState(
        hasContainerEvidence: hasContainerEvidence,
        hasKeychainIdentity: try IdentityManager.storedIdentityExists(),
        hasClassicalIdentity: try IdentityManager.classicalIdentityExists(),
        hasClassicalMove: try IdentityMoveStage().isClassical()
          || IdentityMoveSourceJournal().isClassical())
      switch installationState {
      case .classicalIdentity(let cancelledMove):
        return StartupResult(
          services: nil, errorMessage: nil,
          gate: .classicalIdentity(cancelledMove: cancelledMove))
      case .reinstallRecovery:
        return StartupResult(
          services: nil,
          errorMessage: "Pigeon found an identity from a previous installation, but its local "
            + "messages and session state are gone. Starting fresh creates a new identity.",
          gate: .reinstallRecovery)
      case .freshInstall where !allowFirstLaunch:
        return StartupResult(
          services: nil,
          errorMessage: "Start with a new identity or move one from your old phone.",
          gate: .firstLaunch)
      case .freshInstall, .existingInstall, .missingIdentity:
        return nil
      }
    } catch {
      return StartupResult(
        services: nil,
        errorMessage: "Pigeon could not check its stored identity.")
    }
  }

  private static func createServices(protectedDataAvailable: Bool) -> StartupResult {
    do {
      let identity = try IdentityManager(creationPolicy: StartupPolicy.identityCreationPolicy(
        protectedDataAvailable: protectedDataAvailable))
      let mode = StartupPolicy.mode(
        protectedDataAvailable: protectedDataAvailable, identityReadable: true)
      guard mode != .waitForUnlock else { return waitingForUnlock() }
      let services = makeServices(identity: identity)
      if protectedDataAvailable {
        do {
          try LockedDeliveryMigration.run(identity: identity)
        } catch {
          services.session.note(.lockedDeliveryMigrationFailed)
        }
      }
      return StartupResult(services: services, errorMessage: nil)
    } catch {
      if !protectedDataAvailable { return waitingForUnlock() }
      return StartupResult(
        services: nil,
        errorMessage: "Pigeon could not load its device identity.")
    }
  }

  static func waitingForUnlock() -> StartupResult {
    StartupResult(
      services: nil,
      errorMessage: "Waiting for the device to unlock before loading identity keys.")
  }

  static func makeServices(identity: IdentityManager) -> AppServices {
    let session = SessionManager(identity: identity)
    let notifier = MessageNotifier()
    notifier.start()
    session.onIncomingNotification = { notifier.notifyIncomingMessage() }
    notifier.handlesIncomingItself = { [weak session] in
      session.map { $0.isUnlocked && $0.isAppActive } ?? false
    }
    notifier.onRelayPush = { [weak session] in session?.relayPushArrived() }
    #if os(iOS)
      RemoteNotificationManager.shared.onToken = { [weak session] token in
        session?.setPushToken(token)
      }
      RemoteNotificationManager.shared.onSilentPush = { [weak session] push in
        await session?.cloudHistory?.received(push) == true
      }
      startPushWakeups()
    #endif
    session.drainWhileLocked()
    return AppServices(identity: identity, session: session, notifier: notifier)
  }

  #if os(iOS)
    static func startPushWakeups() {
      startPushWakeups(defaults: .standard) { RemoteNotificationManager.shared.enable() }
    }

    static func startPushWakeups(defaults: UserDefaults, enable: () -> Void) {
      if RelaySettings.isPushEnabled(in: defaults) { enable() }
    }
  #endif

  static func resumeCleanSlateIfNeeded() throws {
    let recovery = CleanSlateRecovery()
    guard recovery.isPending else { return }
    if try recovery.finishCleanupIfNeeded() { return }
    let targets = try recovery.targets()
    guard SessionPersistence.wipeDefaultStoreFamily() else {
      throw CleanSlateError.wipeFailed
    }
    try EngineBackground.shared?.erase()
    CoreCheckpointStore.clearCheckpointEvidence()
    try CoreIdentityProvider.deleteStoredScopedKeys()
    try IdentityMoveStage().discardIfClassical()
    try IdentityMoveSourceJournal().discardIfClassical()
    try IdentityManager.installRoot(seed: targets.identitySeed)
    try IdentityManager.deleteClassicalRoot()
    try Vault.replaceStoredKeyAfterCleanSlate(with: targets.vaultKey)
    IdentityManager.markContainerInitialized()
    try recovery.finish()
  }
}

/// Why startup stopped before building services and is waiting on the user.
enum StartupGate: Equatable {
  case firstLaunch
  case reinstallRecovery
  case stagedMove
  case classicalIdentity(cancelledMove: Bool)
}

struct StartupResult {
  let services: AppServices?
  let errorMessage: String?
  var gate: StartupGate?
}

struct AppServices {
  let identity: IdentityManager
  let session: SessionManager
  let notifier: MessageNotifier
}
