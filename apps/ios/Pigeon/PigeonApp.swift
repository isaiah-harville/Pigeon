import CryptoKit
import SwiftUI

#if os(iOS)
  import Combine
  import UIKit
#endif

@main
struct PigeonApp: App {
  @Environment(\.scenePhase) private var scenePhase

  #if os(iOS)
    @UIApplicationDelegateAdaptor(AppDelegate.self) private var appDelegate
  #endif

  /// Startup fails on a background relaunch while the device is locked, because the
  /// identity keys are unreadable. It retries on unlock instead of crashing.
  @State private var services: AppServices?
  @State private var startupError: String?
  @State private var startupGate: StartupGate?
  @State private var moveDisplayName = ""
  @State private var vault = Vault()

  @State private var pendingContactCode: String?
  @State private var pendingGroupInviteCode: String?

  init() {
    let startup = StartupBootstrap.loadServices()
    _services = State(initialValue: startup.services)
    _startupError = State(initialValue: startup.errorMessage)
    _startupGate = State(initialValue: startup.gate)
  }

  var body: some Scene {
    WindowGroup {
      rootContent
        .privacyShield {
          services?.session.isUnlocked == true && !vault.isAuthenticating
        }
        .onOpenURL(perform: queueContactImport)
        .task { retryStartupIfNeeded() }
        .onChange(of: scenePhase) { _, phase in
          if phase == .active { retryStartupIfNeeded() }
          services?.session.setAppActive(phase == .active)
        }
        #if os(iOS)
          .onReceive(NotificationCenter.default.publisher(
            for: UIApplication.protectedDataDidBecomeAvailableNotification)) { _ in
            retryStartupIfNeeded()
          }
          .onReceive(NotificationCenter.default.publisher(
            for: UIApplication.userDidTakeScreenshotNotification)) { _ in
            services?.session.reportScreenshotTaken()
          }
        #endif
    }
  }

  @ViewBuilder
  private var rootContent: some View {
    if let services {
      ContentView(
        pendingContactCode: $pendingContactCode,
        pendingGroupInviteCode: $pendingGroupInviteCode
      )
      .environment(services.identity)
      .environment(services.session)
      .environment(vault)
      .environment(\.cleanSlateAction, CleanSlateAction(perform: performCleanSlate))
      .environment(
        \.identityMoveAction,
        IdentityMoveAction(
          retireSource: retireSourceForMove, completeSource: completeSourceMove))
    } else if case .classicalIdentity(let cancelledMove) = startupGate {
      IdentityUpgradeView(cancelsMove: cancelledMove) {
        try await performIdentityUpgrade(cancelledMove: cancelledMove)
      }
    } else {
      StartupRecoveryView(
        message: startupError,
        gate: startupGate,
        startFresh: startupGate == .reinstallRecovery
          ? performReinstallFreshStart : beginFirstLaunch,
        moveCompleted: retryStartupIfNeeded,
        discardMove: discardStagedMove)
    }
  }

  private func queueContactImport(_ url: URL) {
    let code = url.absoluteString
    if ContactCard(scanned: code) != nil {
      pendingContactCode = code
    } else if GroupInviteLink(scanned: code) != nil {
      pendingGroupInviteCode = code
    }
  }

  private func retryStartupIfNeeded() {
    guard services == nil else { return }
    let startup = StartupBootstrap.loadServices()
    apply(startup)
  }

  private func apply(_ startup: StartupResult) {
    services = startup.services
    startupError = startup.errorMessage
    startupGate = startup.gate
  }

  private func beginFirstLaunch() throws {
    guard services == nil, startupGate == .firstLaunch else {
      throw CleanSlateError.recoveryStateFailed()
    }
    try CoreIdentityProvider.deleteStoredScopedKeys()
    apply(StartupBootstrap.loadServices(allowFirstLaunch: true))
    guard services != nil else { throw CleanSlateError.serviceRestartFailed() }
  }

  private func discardStagedMove() async throws {
    guard services == nil, startupGate == .stagedMove else {
      throw IdentityMoveStage.StageError.invalidState
    }
    try await vault.authorizeDestructiveAction(
      reason: "Discard the staged Pigeon device move")
    try IdentityMoveStage().discardUnretired()
    startupGate = .firstLaunch
    startupError = "The staged move was discarded. Start with a new identity."
  }

  /// Runs only after the user confirmed on `IdentityUpgradeView`.
  private func performIdentityUpgrade(cancelledMove: Bool) async throws {
    try await resetToNewIdentity(
      from: .classicalIdentity(cancelledMove: cancelledMove),
      reason: "Erase Pigeon data and create a post-quantum identity")
  }

  /// The reset is a Clean Slate, so a crash part way resumes it on the next
  /// launch.
  private func resetToNewIdentity(from gate: StartupGate, reason: String) async throws {
    guard services == nil, startupGate == gate else {
      throw CleanSlateError.recoveryStateFailed()
    }
    try await vault.authorizeDestructiveAction(reason: reason)
    try CleanSlateRecovery().begin()
    try StartupBootstrap.resumeCleanSlateIfNeeded()
    apply(StartupBootstrap.loadServices())
    guard services != nil else { throw CleanSlateError.serviceRestartFailed() }
  }

  private func retireSourceForMove() async throws {
    guard let current = services, vault.key != nil else {
      throw CleanSlateError.wipeFailed
    }
    moveDisplayName = current.session.myName
    try await retireCurrentIdentity(current)
  }

  private func completeSourceMove() {
    guard let key = vault.key else {
      services = nil
      startupError = "The old phone retired its identity. Reopen Pigeon to finish setup."
      return
    }
    Task {
      do {
        try await rebuildServices(afterCleanSlateWith: key, displayName: moveDisplayName)
      } catch {
        services = nil
        startupError = "The old phone retired its identity. Reopen Pigeon to finish setup."
      }
    }
  }

  private func performReinstallFreshStart() async throws {
    try await resetToNewIdentity(
      from: .reinstallRecovery,
      reason: "Remove the identity left by the previous Pigeon installation")
  }

  private func performCleanSlate(_ scope: CleanSlateScope) async throws {
    guard let current = services, vault.key != nil else {
      throw CleanSlateError.wipeFailed
    }
    try await vault.authorizeDestructiveAction(
      reason: "Erase Pigeon messages and rotate your identity")
    if scope == .phoneAndICloud { try await current.session.deleteHistoryFromICloud() }
    let displayName = current.session.myName
    let recovery = CleanSlateRecovery()
    if try recovery.finishCleanupIfNeeded() {
      guard let key = vault.key else { throw CleanSlateError.vaultRotationFailed() }
      try await rebuildServices(afterCleanSlateWith: key, displayName: displayName)
      return
    }
    try await retireCurrentIdentity(current)
    guard let key = vault.key else { throw CleanSlateError.vaultRotationFailed() }
    try await rebuildServices(afterCleanSlateWith: key, displayName: displayName)
  }

  private func retireCurrentIdentity(_ current: AppServices) async throws {
    let recovery = CleanSlateRecovery()
    try recovery.begin()
    let targets = try recovery.targets()
    try await current.session.prepareCleanSlate(identitySeed: targets.identitySeed) {
      try vault.replaceKeyAfterCleanSlate(with: targets.vaultKey)
    }
    try recovery.finish()
  }

  private func rebuildServices(afterCleanSlateWith key: SymmetricKey, displayName: String)
    async throws
  {
    let startup = StartupBootstrap.loadServices()
    guard let replacement = startup.services else {
      services = nil
      startupError = startup.errorMessage
      throw CleanSlateError.serviceRestartFailed()
    }
    do {
      try await replacement.session.attachStore(EncryptedStore(key: key))
      replacement.session.setMyName(displayName)
    } catch {
      services = replacement
      startupError = "Pigeon erased its local state but could not restart it."
      throw CleanSlateError.serviceRestartFailed(cause: error)
    }
    services = replacement
    startupError = nil
  }

}

#if os(iOS)
  final class AppDelegate: NSObject, UIApplicationDelegate {
    func application(
      _: UIApplication,
      didRegisterForRemoteNotificationsWithDeviceToken deviceToken: Data
    ) {
      Task { @MainActor in RemoteNotificationManager.shared.didRegister(tokenData: deviceToken) }
    }

    func application(
      _: UIApplication,
      didFailToRegisterForRemoteNotificationsWithError error: Error
    ) {
      Task { @MainActor in RemoteNotificationManager.shared.didFail(error) }
    }

    func application(
      _: UIApplication, didReceiveRemoteNotification push: [AnyHashable: Any]
    ) async -> UIBackgroundFetchResult {
      await RemoteNotificationManager.shared.onSilentPush?(push) == true ? .newData : .noData
    }
  }
#endif

private struct StartupRecoveryView: View {
  let message: String?
  let gate: StartupGate?
  let startFresh: @MainActor () async throws -> Void
  let moveCompleted: @MainActor @Sendable () -> Void
  let discardMove: @MainActor () async throws -> Void

  @State private var isStartingFresh = false
  @State private var freshStartError: String?
  @State private var showMove = false
  @State private var showDiscardMove = false
  @State private var asksAboutOldPhone = false
  @AppStorage(DeviceSetup.key) private var deviceSetup = DeviceSetup.done

  var body: some View {
    VStack(spacing: 16) {
      Image(systemName: "lock.shield")
        .font(.system(size: 42, weight: .semibold))
        .foregroundStyle(.tint)
      Text(title)
        .font(.title2.weight(.semibold))
      Text(message ?? "Unlock your device and open Pigeon again.")
        .font(.body)
        .foregroundStyle(.secondary)
        .multilineTextAlignment(.center)
      recoveryActions
      if let freshStartError {
        Text(freshStartError).font(.footnote).foregroundStyle(.red)
      }
    }
    .sheet(isPresented: $showMove) {
      IdentityMoveView(
        mode: .destination, sourceSession: nil,
        action: IdentityMoveAction(
          retireSource: { throw IdentityMoveStage.StageError.unavailable },
          completeSource: { moveCompleted() }))
    }
    .confirmationDialog(
      "Will you keep using your old phone?", isPresented: $asksAboutOldPhone,
      titleVisibility: .visible
    ) {
      Button("Yes, Use Both") { start(asking: .link) }
      Button("No, Move to This iPhone") {
        deviceSetup = .done
        showMove = true
      }
      Button("Cancel", role: .cancel) {}
    } message: {
      Text(
        "Use both to link this iPhone to your old phone. Moving ends Pigeon on the old phone. A "
          + "linked iPhone can't take a move until you erase Pigeon on it.")
    }
    .confirmationDialog(
      "Discard this move?",
      isPresented: $showDiscardMove,
      titleVisibility: .visible
    ) {
      Button("Discard staged identity", role: .destructive) {
        Task {
          do { try await discardMove() } catch {
            freshStartError = "The staged move could not be discarded."
          }
        }
      }
    } message: {
      Text(
        "If the old phone has already retired, this permanently loses the staged identity "
          + "and group access.")
    }
    .padding()
  }

  private func start(asking setup: DeviceSetup) {
    isStartingFresh = true
    freshStartError = nil
    deviceSetup = setup
    Task {
      do { try await startFresh() } catch {
        freshStartError = "Pigeon could not finish the fresh start. Try again."
      }
      isStartingFresh = false
    }
  }

  private var title: String {
    switch gate {
    case .reinstallRecovery: "Previous installation found"
    case .firstLaunch, .stagedMove: "Set up Pigeon"
    case .classicalIdentity, nil: "Pigeon is locked"
    }
  }

  @ViewBuilder
  private var recoveryActions: some View {
    if gate == .reinstallRecovery || gate == .firstLaunch {
      Button("Start with a new identity") { start(asking: .done) }
        .disabled(isStartingFresh)
    }
    if gate == .firstLaunch, DeviceLinking.isOn {
      Button("I already use Pigeon") { asksAboutOldPhone = true }
        .buttonStyle(.borderedProminent)
        .disabled(isStartingFresh)
    } else if gate == .firstLaunch || gate == .stagedMove {
      Button(gate == .stagedMove ? "Reconnect old phone" : "Receive from old phone") {
        showMove = true
      }
      .buttonStyle(.borderedProminent)
    }
    if gate == .stagedMove {
      Button("Discard move and start fresh", role: .destructive) {
        showDiscardMove = true
      }
    }
  }
}
