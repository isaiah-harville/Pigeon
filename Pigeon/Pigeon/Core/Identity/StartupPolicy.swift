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
  /// made with it. Only the user's confirmed upgrade replaces it.
  case classicalIdentity
}

enum StartupPolicy {

  static func installationState(
    hasContainerEvidence: Bool, hasKeychainIdentity: Bool, hasClassicalIdentity: Bool
  ) -> InstallationState {
    if hasClassicalIdentity {
      return hasContainerEvidence ? .classicalIdentity : .reinstallRecovery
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
