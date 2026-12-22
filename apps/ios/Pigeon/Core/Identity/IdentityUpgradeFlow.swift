/// The user's path from a classical identity to a post-quantum one. Nothing is
/// erased before `.upgrading`, and only `.confirm` from `.confirming` reaches it.
enum IdentityUpgradeFlow: Equatable {
  case notice
  case confirming
  /// The user said not now. Pigeon stays offline and nothing is deleted.
  case paused
  case upgrading
  case failed

  enum Event {
    case requestUpgrade
    case confirm
    case cancel
    case decline
    case review
    case upgradeFailed
  }

  func next(_ event: Event) -> IdentityUpgradeFlow {
    switch (self, event) {
    case (.notice, .requestUpgrade), (.failed, .requestUpgrade): .confirming
    case (.confirming, .confirm): .upgrading
    case (.confirming, .cancel): .notice
    case (.notice, .decline), (.failed, .decline): .paused
    case (.paused, .review): .notice
    case (.upgrading, .upgradeFailed): .failed
    default: self
    }
  }
}
