import Foundation

enum StartupMode: Equatable {
  case unlocked
  case lockedTransportOnly
  case waitForUnlock
}

enum InstallationState: Equatable {
  case freshInstall
  case existingInstall
  case reinstallRecovery
  case missingIdentity
  /// An install from before post-quantum Pigeon: an Ed25519 root and the state
  /// made with it, or a device move staged with classical keys. Only the
  /// user's confirmed upgrade replaces it; `cancelledMove` says the upgrade
  /// also cancels that move.
  case classicalIdentity(cancelledMove: Bool)
}

enum StartupPolicy {

  /// A classical move cannot finish once either phone runs this build, so it
  /// leads to the upgrade even on a receiving phone with no identity of its own.
  static func installationState(
    hasContainerEvidence: Bool, hasKeychainIdentity: Bool, hasClassicalIdentity: Bool,
    hasClassicalMove: Bool
  ) -> InstallationState {
    if hasClassicalMove { return .classicalIdentity(cancelledMove: true) }
    if hasClassicalIdentity {
      return hasContainerEvidence ? .classicalIdentity(cancelledMove: false) : .reinstallRecovery
    }
    return switch (hasContainerEvidence, hasKeychainIdentity) {
    case (false, false): .freshInstall
    case (true, true): .existingInstall
    case (false, true): .reinstallRecovery
    case (true, false): .missingIdentity
    }
  }

  static func identityCreationPolicy(
    protectedDataAvailable: Bool
  ) -> IdentityCreationPolicy {
    protectedDataAvailable ? .allowCreation : .existingOnly
  }

  static func shouldAttemptIdentityLoad(
    protectedDataAvailable: Bool, backgroundDeliveryEnabled: Bool
  ) -> Bool {
    protectedDataAvailable || backgroundDeliveryEnabled
  }

  static func mode(
    protectedDataAvailable: Bool, backgroundDeliveryEnabled: Bool,
    identityReadable: Bool
  ) -> StartupMode {
    if protectedDataAvailable { return identityReadable ? .unlocked : .waitForUnlock }
    guard backgroundDeliveryEnabled, identityReadable else { return .waitForUnlock }
    return .lockedTransportOnly
  }
}
