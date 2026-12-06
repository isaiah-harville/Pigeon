//  Deposits go only to the relays the recipient advertises. A contact with no
//  advertised relays is unreachable over the internet, because the recipient
//  never reads our relays. Address-less flood packets never go over a relay.
//  Receiving proves mailbox ownership with the ML-DSA-65 root key whose hash is
//  the mailbox address, so a relay learns that public key, never content.

import Foundation
import Network

@MainActor
@Observable
final class RelayTransport: Transport {

  enum LinkState: Equatable {
    case disabled
    case connecting
    case online
    case failed
    case incompatible
  }

  let kind: TransportKind? = .relay
  private(set) var linkState: LinkState = .disabled

  private(set) var onlineRelayHosts: [String] = []

  private(set) var readyRelayURLs: Set<URL> = []
  private(set) var incompatibleRelayURLs: Set<URL> = []
  var onCompatibilityChange: ((Set<URL>) -> Void)?

  var status: TransportStatus { .idle }
  var connectedPeerCount: Int { 0 }
  var onMessage: ((_ message: Data, _ peerID: String) -> TransportMessageDisposition)?
  var onConnectivity: (() -> Void)?

  /// The mailbox this device reads. `nil` when there is no ML-DSA-65 root, so
  /// own relays are never authenticated.
  private let mailbox: MailboxOwner?
  var recipients: () -> [Data] = { [] }
  var relaysForRecipient: (Data) -> [URL] = { _ in [] }
  var preferredRelayForRecipient: (Data) -> URL? = { _ in nil }

  /// Sent only to our own authenticated relays, which already know our mailbox,
  /// never to publish-only contact relays. Relays without a push gateway reply
  /// to a registration with an error that is ignored.
  var pushToken: String? { pushRegistrations.current }
  var pushRegistrations: PushRegistrations
  private(set) var isEnabled: Bool
  @ObservationIgnored let pushStore: PushRegistrationStore

  var myRelays: [URL] = []
  /// Relays this device dropped that may still hold mail. They are read, but
  /// not advertised and not registered for push.
  private(set) var drainingRelays: [URL] = []
  /// Asked when a dropped relay looks empty; true stops reading it.
  var onDrained: ((URL) -> Bool)?

  private let urlSession = URLSession(configuration: .default)
  var connections: [URL: Connection] = [:]

  /// Bounded so a peer that stays unreachable can't grow it without limit.
  var pendingDeposits = DepositQueue(bound: 256)
  var unconfirmedDepositCount = 0
  @ObservationIgnored var depositRetryTask: Task<Void, Never>?
  /// Frames on one socket leave in send order, so an ack never overtakes the
  /// auth it follows.
  @ObservationIgnored private var socketWrites: [ObjectIdentifier: (Int, Task<Void, Never>)] = [:]
  @ObservationIgnored private var socketWriteSequence = 0

  @ObservationIgnored let pathMonitor = NWPathMonitor()
  @ObservationIgnored var networkAvailable = true

  final class Connection {
    let authenticate: Bool
    var socket: URLSessionWebSocketTask?
    var task: Task<Void, Never>?
    var ready = false
    /// The relay negotiated mailbox protocol 6.
    var quietAndLive = false
    var lastEnvelope = ContinuousClock.now
    /// Envelopes this subscription received but did not acknowledge, which
    /// the relay still holds.
    var unacknowledged = 0
    /// Tokens whose `unregister_push` this socket sent and the relay has not
    /// yet answered. The relay answers frames in order.
    var unansweredPushRemovals: [String] = []
    init(authenticate: Bool) { self.authenticate = authenticate }
  }

  /// The transport never holds key material; `sign` stays with the
  /// Keychain-backed identity.
  struct MailboxOwner {
    let address: Data
    let publicKey: Data
    let sign: (Data) -> Data?
  }

  init(mailbox: MailboxOwner?, enabled: Bool, pushStore: PushRegistrationStore) {
    self.mailbox = mailbox
    self.pushStore = pushStore
    pushRegistrations = pushStore.load()
    isEnabled = enabled
    startPathMonitor()
  }

  deinit { pathMonitor.cancel() }

  /// Reads `myRelays` and the dropped relays in `draining`, and keeps
  /// publish-only connections to contacts' relays.
  func reconfigure(_ myRelays: [URL], draining: [URL]) {
    self.myRelays = myRelays
    drainingRelays = draining.filter { !myRelays.contains($0) }
    guard isEnabled else {
      refreshLinkState()
      return
    }
    let reading = myRelays + drainingRelays
    let contactRelays = myRelays.isEmpty ? [] : recipients().flatMap { relaysForRecipient($0) }
    let wanted = Self.wantedConnections(myRelays: reading, contactRelays: contactRelays)
    let previousIncompatible = incompatibleRelayURLs
    incompatibleRelayURLs = Self.retainedIncompatibleRelays(
      current: incompatibleRelayURLs, wanted: wanted)

    for (url, connection) in connections where !wanted.contains(url) {
      connection.task?.cancel()
      connection.socket?.cancel(with: .goingAway, reason: nil)
      connections[url] = nil
    }
    for url in wanted {
      let shouldAuth = reading.contains(url)
      let retryCompatibility = incompatibleRelayURLs.contains(url)
      if let existing = connections[url] {
        if existing.authenticate == shouldAuth && !retryCompatibility { continue }
        existing.task?.cancel()
        existing.socket?.cancel(with: .goingAway, reason: nil)
        connections[url] = nil
      }
      let connection = Connection(authenticate: shouldAuth)
      connections[url] = connection
      connection.task = Task { [weak self] in await self?.supervise(url) }
    }
    if previousIncompatible != incompatibleRelayURLs {
      onCompatibilityChange?(incompatibleRelayURLs)
    }
    refreshLinkState()
  }

  func refreshConnections() {
    guard isEnabled else { return }
    guard !connections.isEmpty || !myRelays.isEmpty else { return }
    for connection in connections.values {
      connection.task?.cancel()
      connection.socket?.cancel(with: .goingAway, reason: nil)
    }
    connections.removeAll()
    reconfigure(myRelays, draining: drainingRelays)
  }

  func setEnabled(_ enabled: Bool) {
    guard isEnabled != enabled else { return }
    isEnabled = enabled
    if enabled {
      reconfigure(myRelays, draining: drainingRelays)
    } else {
      for connection in connections.values {
        connection.task?.cancel()
        connection.socket?.cancel(with: .goingAway, reason: nil)
      }
      connections.removeAll()
      onlineRelayHosts = []
      readyRelayURLs = []
      linkState = .disabled
    }
  }

}

extension RelayTransport {

  func supervise(_ url: URL) async {
    var backoff = 1.0
    while !Task.isCancelled {
      do {
        try await serve(url)
        backoff = 1.0
      } catch RelayError.incompatible {
        guard !Task.isCancelled else { break }
        connections[url]?.ready = false
        markIncompatible(url)
        refreshLinkState()
        break
      } catch {
        guard !Task.isCancelled else { break }
        let wasReady = connections[url]?.ready == true
        connections[url]?.ready = false
        refreshLinkState()
        if wasReady { backoff = 1.0 }
      }
      if Task.isCancelled { break }
      try? await Task.sleep(for: .seconds(min(backoff, 30)))
      backoff = min(backoff * 2, 30)
    }
  }

  private func serve(_ url: URL) async throws {
    guard let connection = connections[url] else { return }
    let socket = urlSession.webSocketTask(with: url)
    connection.socket = socket
    socket.resume()

    connection.quietAndLive = try await negotiateProtocol(with: socket) >= MailboxProtocol.version
    markCompatible(url)

    if connection.authenticate {
      try await authenticate(socket)
      syncPushRegistration(over: connection, socket: socket, relay: url)
    }

    connection.ready = true
    refreshLinkState()
    flushPendingDeposits()
    onConnectivity?()

    let heartbeat = Task { [weak self] in await self?.keepAlive(socket) }
    defer { heartbeat.cancel() }
    let drainWatch = startDrainWatch(url, connection)
    defer { drainWatch?.cancel() }

    while !Task.isCancelled {
      let message = try await receive(socket)
      switch Self.classifyInbound(message) {
      case .envelope(let envelope):
        consume(envelope, from: url, over: connection, socket: socket)
      case .signal(let ciphertext):
        _ = onMessage?(ciphertext, "relay:\(host(url))")
      case .published(let requestID):
        confirmDeposit(requestID: requestID)
      case .error(_, let requestID):
        if let requestID,
          pendingDeposits.deposits.contains(where: { $0.requestID == requestID })
        {
          scheduleDepositRetry()
        }
      case .pushUnregistered:
        confirmPushRemoval(over: connection, relay: url)
      case .ignored:
        break
      }
    }
  }

  private func confirmDeposit(requestID: String) {
    guard pendingDeposits.acknowledge(requestID: requestID) else { return }
    unconfirmedDepositCount = pendingDeposits.count
    if pendingDeposits.isEmpty {
      depositRetryTask?.cancel()
      depositRetryTask = nil
    }
  }

  private func consume(
    _ envelope: InboundFrame.Envelope, from url: URL, over connection: Connection,
    socket: URLSessionWebSocketTask
  ) {
    let disposition =
      onMessage?(envelope.ciphertext, "relay:\(host(url))") ?? .retryAfterRestart
    connection.lastEnvelope = .now
    // Delete only after the session layer confirms both message and ratchet are durable.
    if Self.shouldAcknowledge(disposition) {
      send(socket, MailboxProtocol.ackFrame(id: envelope.id))
    } else {
      connection.unacknowledged += 1
    }
  }

  static func shouldAcknowledge(_ disposition: TransportMessageDisposition) -> Bool {
    disposition == .consumed
  }

  private func authenticate(_ socket: URLSessionWebSocketTask) async throws {
    guard let mailbox else { throw RelayError.handshake }
    send(socket, MailboxProtocol.subscribeFrame(mailboxHex: mailbox.address.hexEncoded))
    guard let challenge = try await MailboxProtocol.handshakeFrame({ try await receive(socket) }),
      let auth = MailboxProtocol.answer(
        challenge: challenge, publicKey: mailbox.publicKey, sign: mailbox.sign)
    else { throw RelayError.handshake }
    send(socket, auth)
    let result = try await MailboxProtocol.handshakeFrame { try await receive(socket) }
    guard result?["type"] as? String == "ok" else { throw RelayError.handshake }
  }

  /// Queues `object` on `socket` behind any earlier write to it. A failed
  /// write is not retried here: an unsent ack is redelivered by the relay and
  /// an unsent deposit stays in `pendingDeposits` until a receipt arrives.
  func send(_ socket: URLSessionWebSocketTask, _ object: [String: Any]) {
    guard let data = try? JSONSerialization.data(withJSONObject: object) else { return }
    guard let text = String(bytes: data, encoding: .utf8) else { return }
    let key = ObjectIdentifier(socket)
    let previous = socketWrites[key]?.1
    socketWriteSequence &+= 1
    let sequence = socketWriteSequence
    let write = Task { [weak self] in
      await previous?.value
      try? await socket.send(.string(text))
      if self?.socketWrites[key]?.0 == sequence { self?.socketWrites[key] = nil }
    }
    socketWrites[key] = (sequence, write)
  }

  private func negotiateProtocol(with socket: URLSessionWebSocketTask) async throws -> Int {
    send(socket, MailboxProtocol.helloFrame())
    let result = try await receive(socket)
    guard result["type"] as? String == "compatible",
      let selected = result["protocol_version"] as? Int,
      (Self.minimumProtocolVersion...Self.maximumProtocolVersion).contains(selected)
    else {
      if result["type"] as? String == "incompatible" { throw RelayError.incompatible }
      throw RelayError.handshake
    }
    return selected
  }

  private func receive(_ socket: URLSessionWebSocketTask) async throws -> [String: Any] {
    try RelaySocket.object(
      from: await RelaySocket.receive(over: socket),
      maximumBytes: MailboxProtocol.maximumFrameBytes)
  }

  private func refreshLinkState() {
    guard isEnabled else {
      onlineRelayHosts = []
      readyRelayURLs = []
      linkState = .disabled
      return
    }
    onlineRelayHosts = myRelays.compactMap { connections[$0]?.ready == true ? host($0) : nil }
    readyRelayURLs = Set(connections.keys.filter(canDeposit))
    if myRelays.isEmpty {
      linkState = .disabled
    } else if !onlineRelayHosts.isEmpty {
      linkState = .online
    } else if myRelays.allSatisfy({ incompatibleRelayURLs.contains($0) }) {
      linkState = .incompatible
    } else {
      linkState = .connecting
    }
  }

  func canDeposit(to url: URL) -> Bool {
    guard let connection = connections[url] else { return false }
    return connection.ready && connection.socket != nil
  }

  private func host(_ url: URL) -> String { url.host ?? url.absoluteString }

  private func markIncompatible(_ url: URL) {
    guard incompatibleRelayURLs.insert(url).inserted else { return }
    onCompatibilityChange?(incompatibleRelayURLs)
  }

  private func markCompatible(_ url: URL) {
    guard incompatibleRelayURLs.remove(url) != nil else { return }
    onCompatibilityChange?(incompatibleRelayURLs)
  }
}
