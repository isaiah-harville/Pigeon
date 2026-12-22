import Foundation
import PigeonClientSDK

/// Whether the engine may connect, and to which relays. Every connection opens
/// and closes here, so none can stay open while the user has Connectivity off,
/// a move has frozen this phone, or a failed save has paused messaging.
extension SessionManager {
  private var mayUseRelays: Bool {
    ConnectivitySettings.isEnabled && isPersistenceHealthy && !isIdentityMoveFrozen
  }

  func applyConnectivity() {
    if !mayUseRelays { attachmentTransfers.cancelAll() }
    relayURLs = RelaySettings.urls().filter { !incompatibleRelayURLs.contains($0) }
    connections?.want(
      EngineConnections.Wanted(isOn: mayUseRelays, relays: AppState.usable(relayURLs)))
  }

  /// Called after the engine started, stopped, or took other relays.
  func connectionsChanged(_ changed: Bool) {
    if !changed { note(.relayChangeFailed) }
    updateBackground()
    refreshConnections()
    absorbEngineEvents()
  }

  func refreshConnections() {
    guard let engine else { return }
    let statuses = (try? engine.relayStates()) ?? []
    let online = Set(statuses.filter { $0.state == .online }.compactMap { URL(string: $0.url) })
    let connected = !online.isSubset(
      of: relayStatuses.filter { $0.state == .online }.compactMap { URL(string: $0.url) })
    if relayStatuses != statuses { relayStatuses = statuses }
    if !RelaySettings.signInRemoved.isDisjoint(with: online) {
      RelaySettings.signInRemoved.subtract(online)
    }
    let incompatible = statuses.filter { status in
      if case .incompatible = status.state { return !status.dropped }
      return false
    }
    let left = Set(incompatible.compactMap { URL(string: $0.url) }).subtracting(
      incompatibleRelayURLs)
    if !left.isEmpty {
      incompatibleRelayURLs.formUnion(left)
      applyConnectivity()
    }
    refreshGroupConnections(engine)
    // The extension may have taken mail off this relay before it connected.
    if connected { drainMailboxSpool() }
  }

  private func refreshGroupConnections(_ engine: any MessagingClientProtocol) {
    let states = engine.groupRelayStates()
    func groups(in wanted: GroupRelayState) -> Set<Data> {
      Set(states.filter { $0.value == wanted }.keys.compactMap(Data.init(hexEncoded:)))
    }
    let registering = groups(in: .registering)
    if pendingGroupRegistrationIDs != registering { pendingGroupRegistrationIDs = registering }
    let full = groups(in: .full)
    if groupRelayCapacityLimited != full { groupRelayCapacityLimited = full }
  }

  func setRelayEntries(_ entries: [RelayEntry]) {
    let known = Set(RelaySettings.urls())
    RelaySettings.setEntries(entries)
    let wanted = Set(RelaySettings.urls())
    // One just turned on gets a fresh try.
    incompatibleRelayURLs.formIntersection(wanted.intersection(known))
    RelaySettings.signInRemoved.formIntersection(entries.map(\.url))
    applyConnectivity()
  }

  /// Contacts hear about one of these again only once it answers.
  func recheckIncompatibleRelays() {
    guard mayUseRelays else { return }
    for url in incompatibleRelayURLs {
      Task { [weak self] in
        guard (try? await probeRelay(url: url.absoluteString)) != nil,
          let self, self.incompatibleRelayURLs.remove(url) != nil
        else { return }
        self.applyConnectivity()
      }
    }
  }

  var relayLinkState: RelayLinkState {
    let entries = RelaySettings.urls()
    guard connectivityEnabled, !entries.isEmpty else { return .disabled }
    let states = relayStatuses.filter { !$0.dropped }.map(\.state)
    if states.contains(.online) { return .online }
    if states.contains(.connecting) { return .connecting }
    if states.isEmpty || states.allSatisfy({ $0 == .stopped }) {
      return incompatibleRelayURLs.isEmpty ? .connecting : .incompatible
    }
    return .failed
  }

  /// Nil while the relay works, connects, or is turned off.
  func relayProblem(_ url: URL) -> RelayProblem? {
    guard connectivityEnabled, RelaySettings.urls().contains(url) else { return nil }
    if incompatibleRelayURLs.contains(url) { return .incompatible }
    guard
      case .offline(let reason) = relayStatuses.first(where: { $0.url == url.absoluteString })?
        .state
    else { return nil }
    let problem = RelayProblem(engineReason: reason)
    return problem == .unreachable && RelaySettings.signInRemoved.contains(url)
      ? .signInRemoved : problem
  }

  var relayHosts: [String] {
    relayStatuses.filter { $0.state == .online && !$0.dropped }
      .compactMap { URL(string: $0.url)?.host }
  }

  /// Called when the app comes back or the network changes, since iOS suspends
  /// sockets without telling them.
  func reconnectRelays() {
    guard mayUseRelays, engine != nil else { return }
    connections?.reconnect()
  }
}
