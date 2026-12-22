import Foundation
import PigeonFFI

/// All cryptography stays in `pigeon-core`. The relay cursor advances only after
/// durable core consumption.
@MainActor
final class GroupRelayTransport {
  typealias Connection = GroupRelayConnection

  typealias ChallengeSigner = (_ groupID: Data, _ nonce: Data) throws -> Data
  typealias MessageConsumer = (_ ciphertext: Data, _ requestID: String) -> GroupRelayMessageOutcome
  typealias CoordinatorConsumer = (
    _ receipt: PigeonCoordinatorReceipt, _ candidate: Data, _ requestID: String
  ) -> Bool

  var onMessage: MessageConsumer?
  var onCoordinatorCandidate: CoordinatorConsumer?
  var onEffectDelivered: ((String) -> Bool)?
  var onAuthenticated: ((_ groupID: Data, _ capabilityID: Data) -> Bool)?
  var onCapacity: ((Data) -> Void)?
  var onCapacityAvailable: ((Data) -> Void)?
  /// Delivers a fetched Welcome drop, or `nil` when the relay no longer has
  /// it. Returns whether the core settled the fetch.
  var onWelcomeFetched: ((_ itemID: String, _ welcome: Data?) -> Bool)? {
    get { welcomeFetcher.onFetched }
    set { welcomeFetcher.onFetched = newValue }
  }

  private let signer: ChallengeSigner
  private let session: URLSession
  private var connections: [Data: Connection] = [:]
  private let welcomeFetcher: GroupWelcomeFetcher

  convenience init(signer: @escaping ChallengeSigner) {
    self.init(session: .shared, signer: signer)
  }

  init(session: URLSession, signer: @escaping ChallengeSigner) {
    self.session = session
    self.signer = signer
    welcomeFetcher = GroupWelcomeFetcher(session: session)
  }

  /// The groups this transport holds a relay connection for.
  var openGroups: Set<Data> { Set(connections.keys) }

  func disconnect() {
    for connection in connections.values {
      stop(connection)
    }
    connections.removeAll()
    welcomeFetcher.disconnect()
  }

  func reconfigure(snapshot: PigeonCoreSnapshot) {
    let active = snapshot.groups.filter { group in
      !group.dissolved
        && group.capabilityPublicKey.count == pigeonSigningPublicKeyBytes
        && group.capabilityID.count == 32
        && Self.endpoint(for: URL(string: group.relayURL)) != nil
    }
    let pendingIDs = Set(
      snapshot.pendingOutbound.compactMap { item in
        (try? item.relayAction()).map { _ in item.destination }
      })
    let activeIDs = Set(active.map(\.coordinationID)).union(pendingIDs)
    for (id, connection) in connections where !activeIDs.contains(id) {
      stop(connection)
      connections[id] = nil
    }
    for group in active {
      let connection: Connection
      if let existing = connections[group.coordinationID], existing.usesSameEndpoint(as: group) {
        existing.group = group
        existing.authorization.requireConfirmation()
        connection = existing
      } else {
        if let existing = connections[group.coordinationID] { stop(existing) }
        connection = Connection(group: group)
        connections[group.coordinationID] = connection
        start(connection)
      }
    }
    reconcileEffects(snapshot.pendingOutbound, groups: snapshot.groups)
    welcomeFetcher.reconcile(snapshot.pendingOutbound)
  }

}

extension GroupRelayTransport {
  private func reconcileEffects(
    _ pending: [PigeonCoreOutboundItem], groups: [PigeonGroupState]
  ) {
    let ids = Set(pending.map(\.id))
    for connection in connections.values { connection.keepEffects(in: ids) }
    for item in pending {
      guard let action = try? item.relayAction() else { continue }
      if connections[item.destination] == nil,
        case .registration(let registration) = action,
        let source = groups.first(where: { group in
          registration.capabilities.contains { capability in
            capability.publicKey == group.capabilityPublicKey
          }
        }),
        let local = registration.capabilities.first(where: { capability in
          capability.publicKey == source.capabilityPublicKey
        })
      {
        let replacement = PigeonGroupState(
          groupID: source.groupID, ownerIdentity: source.ownerIdentity,
          adminIdentities: source.adminIdentities, memberIdentities: source.memberIdentities,
          name: source.name, relayURL: item.relayURL,
          coordinationID: registration.coordinationID, meshEnabled: source.meshEnabled,
          epoch: source.epoch + 1,
          policyRevision: registration.authorizationGeneration, dissolved: source.dissolved,
          capabilityPublicKey: source.capabilityPublicKey, capabilityID: local.capabilityID,
          coordinatorPublicKey: source.coordinatorPublicKey, coordinatorSequence: 0)
        let connection = Connection(group: replacement, confirmsAuthorization: false)
        connections[item.destination] = connection
        start(connection)
      }
      guard let connection = connections[item.destination],
        connection.enqueue(GroupRelayEffect(id: item.id, action: action, delivery: item.delivery))
      else { continue }
      sendNext(connection)
    }
  }

  private func start(_ connection: Connection) {
    connection.supervisor = Task { [weak self, weak connection] in
      guard let self, let connection else { return }
      var backoff = 1.0
      while !Task.isCancelled {
        do {
          try await self.serve(connection)
          backoff = 1
        } catch {
          guard !Task.isCancelled else { break }
          connection.ready = false
          if let awaiting = connection.awaiting {
            connection.queue.insert(awaiting, at: 0)
          }
          connection.awaiting = nil
          connection.socket?.cancel(with: .goingAway, reason: nil)
          self.sendNext(connection)
          try? await Task.sleep(for: .seconds(min(backoff, 30)))
          backoff = min(backoff * 2, 30)
        }
      }
    }
  }

  private func stop(_ connection: Connection) {
    connection.supervisor?.cancel()
    connection.socket?.cancel(with: .goingAway, reason: nil)
  }

  private func serve(_ connection: Connection) async throws {
    guard let url = Self.endpoint(for: URL(string: connection.group.relayURL)) else {
      throw RelayError.protocolError
    }
    let socket = session.webSocketTask(with: url)
    socket.maximumMessageSize = GroupRelayProtocol.maximumFrameBytes
    connection.socket = socket
    socket.resume()
    try await RelaySocket.send(GroupRelayProtocol.hello(), over: socket)
    guard case .compatible(let version, _) = try await GroupRelaySocket.receive(over: socket),
      GroupRelayProtocol.versions.contains(version)
    else { throw RelayError.incompatible }
    connection.quietAndLive = version >= GroupRelayProtocol.version

    let registration = connection.takeRegistration()
    if let registration {
      connection.awaiting = .effect(registration)
      try await register(registration, for: connection, over: socket)
    }
    try await authenticate(connection, over: socket)
    onCapacityAvailable?(connection.group.groupID)
    connection.ready = true
    connection.fetchedAfterConnect = false
    if let registration {
      guard onEffectDelivered?(registration.id) == true else {
        throw RelayError.protocolError
      }
      connection.awaiting = nil
    }
    sendNext(connection)

    while !Task.isCancelled {
      try handle(try await GroupRelaySocket.receive(over: socket), for: connection)
    }
  }

  private func register(
    _ effect: GroupRelayEffect, for connection: Connection, over socket: URLSessionWebSocketTask
  ) async throws {
    try await RelaySocket.send(GroupRelayProtocol.action(effect.action), over: socket)
    let response = try await GroupRelaySocket.receive(over: socket)
    switch response {
    case .registered:
      return
    case .registrationChallenge(let nonce, let difficulty):
      guard case .registration(let value) = effect.action else {
        throw RelayError.protocolError
      }
      let transcript = try GroupRegistrationAdmission.transcript(value)
      let solver = Task.detached(priority: .utility) {
        try GroupRegistrationAdmission.solve(
          transcript: transcript, challenge: nonce, difficulty: difficulty)
      }
      let solution = try await withTaskCancellationHandler {
        try await solver.value
      } onCancel: {
        solver.cancel()
      }
      try await RelaySocket.send(
        GroupRelayProtocol.register(value, admissionSolution: solution), over: socket)
      let completed = try await GroupRelaySocket.receive(over: socket)
      guard case .registered = completed else {
        if case .error("capacity") = completed { onCapacity?(connection.group.groupID) }
        throw RelayError.handshake
      }
    case .error("capacity"):
      onCapacity?(connection.group.groupID)
      throw RelayError.handshake
    default:
      throw RelayError.handshake
    }
  }

  private func authenticate(
    _ connection: Connection,
    over socket: URLSessionWebSocketTask
  ) async throws {
    try await RelaySocket.send(
      GroupRelayProtocol.authenticate(
        coordinationID: connection.group.coordinationID,
        capabilityID: connection.group.capabilityID),
      over: socket)
    let response = try await GroupRelaySocket.handshakeFrame {
      try await GroupRelaySocket.receive(over: socket)
    }
    guard case .challenge(let nonce) = response else {
      if case .error("capacity") = response {
        onCapacity?(connection.group.groupID)
      }
      throw RelayError.handshake
    }
    let signature = try signer(connection.group.groupID, nonce)
    try await RelaySocket.send(GroupRelayProtocol.auth(signature: signature), over: socket)
    let answer = try await GroupRelaySocket.handshakeFrame {
      try await GroupRelaySocket.receive(over: socket)
    }
    guard let access = GroupRelayAccess(authentication: answer) else {
      throw RelayError.handshake
    }
    connection.access = access
    guard
      access == .catchUp
        || connection.confirmAuthorizationIfRequired({
          onAuthenticated?(connection.group.groupID, connection.group.capabilityID) == true
        })
    else {
      throw RelayError.protocolError
    }
  }
}

extension GroupRelayTransport {
  /// Sends the next request when the session is free. Live items that cannot
  /// go out on this session are retired, and every live item done with is
  /// acknowledged to the core.
  func sendNext(_ connection: Connection) {
    defer { acknowledgeLive(connection) }
    guard connection.ready else {
      connection.retireLive()
      return
    }
    guard connection.awaiting == nil, let socket = connection.socket else { return }
    guard let operation = connection.takeNext() else { return }
    connection.awaiting = operation
    Task { [weak self, weak connection] in
      do {
        guard let self, let connection else { return }
        let data = try self.data(for: operation, connection: connection)
        try await RelaySocket.send(data, over: socket)
      } catch {
        connection?.socket?.cancel(with: .internalServerError, reason: nil)
      }
    }
  }

  /// Acknowledging re-enters `reconfigure`, so the list is taken first. One
  /// the core does not take stays for the next call.
  private func acknowledgeLive(_ connection: Connection) {
    let finished = connection.liveToAcknowledge
    connection.liveToAcknowledge = []
    connection.liveToAcknowledge += finished.filter { onEffectDelivered?($0.id) != true }
  }

  func data(for operation: GroupRelayOperation, connection: Connection) throws -> Data {
    switch operation {
    case .effect(let effect):
      if case .coordinatorFetch = effect.action {
        return try GroupRelayProtocol.coordinatorFetch(after: connection.group.coordinatorSequence)
      }
      if case .append(let value) = effect.action {
        switch RelayDelivery(effect.delivery, over: .open(quietAndLive: connection.quietAndLive)) {
        case .live, .retire: return try GroupRelayProtocol.signal(value.ciphertext)
        case .storeQuietly: return try GroupRelayProtocol.append(value.ciphertext, quiet: true)
        case .store, .wait: break
        }
      }
      return try GroupRelayProtocol.action(effect.action)
    case .fetchMessages: return try GroupRelayProtocol.fetch(after: 0)
    case .advance(let sequence): return try GroupRelayProtocol.advance(to: sequence)
    case .fetchCoordinator(let sequence):
      return try GroupRelayProtocol.coordinatorFetch(after: sequence)
    }
  }

}
