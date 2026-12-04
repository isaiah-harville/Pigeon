//  Deposits go only to the relays the recipient advertises. A contact with no
//  advertised relays is unreachable over the internet, because the recipient
//  never reads our relays. Address-less flood packets never go over a relay.
//  Receiving proves mailbox ownership by signing a relay challenge, so a relay
//  learns public keys, never content.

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
  private(set) var log: [String] = []

  private(set) var onlineRelayHosts: [String] = []

  private(set) var readyRelayURLs: Set<URL> = []
  private(set) var incompatibleRelayURLs: Set<URL> = []
  var onCompatibilityChange: ((Set<URL>) -> Void)?

  var status: TransportStatus { .idle }
  var connectedPeerCount: Int { 0 }
  var onMessage: ((_ message: Data, _ peerID: String) -> TransportMessageDisposition)?
  var onConnectivity: (() -> Void)?

  private let mailboxHex: String
  /// The transport never holds key material; signing stays with the
  /// Keychain-backed identity.
  private let sign: (Data) -> Data?
  var recipients: () -> [Data] = { [] }
  var relaysForRecipient: (Data) -> [URL] = { _ in [] }
  var preferredRelayForRecipient: (Data) -> URL? = { _ in nil }

  /// Sent only to our own authenticated relays, which already know our mailbox,
  /// never to publish-only contact relays. Relays without a push gateway reply
  /// with an error that is ignored.
  var pushToken: String?
  private(set) var isEnabled: Bool

  var myRelays: [URL] = []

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
    init(authenticate: Bool) { self.authenticate = authenticate }
  }

  convenience init(mailboxHex: String, sign: @escaping (Data) -> Data?) {
    self.init(mailboxHex: mailboxHex, enabled: true, sign: sign)
  }

  init(mailboxHex: String, enabled: Bool, sign: @escaping (Data) -> Data?) {
    self.mailboxHex = mailboxHex
    isEnabled = enabled
    self.sign = sign
    startPathMonitor()
  }

  deinit { pathMonitor.cancel() }

  func reconfigure(_ myRelays: [URL]) {
    self.myRelays = myRelays
    guard isEnabled else {
      refreshLinkState()
      return
    }
    let contactRelays = myRelays.isEmpty ? [] : recipients().flatMap { relaysForRecipient($0) }
    let wanted = Self.wantedConnections(myRelays: myRelays, contactRelays: contactRelays)
    let previousIncompatible = incompatibleRelayURLs
    incompatibleRelayURLs = Self.retainedIncompatibleRelays(
      current: incompatibleRelayURLs, wanted: wanted)

    for (url, connection) in connections where !wanted.contains(url) {
      connection.task?.cancel()
      connection.socket?.cancel(with: .goingAway, reason: nil)
      connections[url] = nil
    }
    for url in wanted {
      let shouldAuth = myRelays.contains(url)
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
    let configuredRelays = myRelays
    for connection in connections.values {
      connection.task?.cancel()
      connection.socket?.cancel(with: .goingAway, reason: nil)
    }
    connections.removeAll()
    note(.transportRefresh)
    reconfigure(configuredRelays)
  }

  func setEnabled(_ enabled: Bool) {
    guard isEnabled != enabled else { return }
    isEnabled = enabled
    if enabled {
      reconfigure(myRelays)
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
        note(.relayIncompatible)
        refreshLinkState()
        break
      } catch {
        guard !Task.isCancelled else { break }
        let wasReady = connections[url]?.ready == true
        connections[url]?.ready = false
        note(.relayOffline)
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

    try await negotiateProtocol(with: socket)
    markCompatible(url)

    if connection.authenticate { try await authenticate(socket) }

    connection.ready = true
    note(.relayReady)
    refreshLinkState()
    flushPendingDeposits()
    onConnectivity?()

    let heartbeat = Task { [weak self] in await self?.keepAlive(socket) }
    defer { heartbeat.cancel() }

    while !Task.isCancelled {
      let message = try await receive(socket)
      switch Self.classifyInbound(message) {
      case .envelope(let envelope):
        consume(envelope, from: url, over: socket)
      case .published(let requestID):
        if pendingDeposits.acknowledge(requestID: requestID) {
          unconfirmedDepositCount = pendingDeposits.count
          if pendingDeposits.isEmpty {
            depositRetryTask?.cancel()
            depositRetryTask = nil
          }
        }
      case .error(_, let requestID):
        note(.relayError)
        if let requestID,
          pendingDeposits.deposits.contains(where: { $0.requestID == requestID })
        {
          scheduleDepositRetry()
        }
      case .ignored:
        break
      }
    }
  }

  private func consume(
    _ envelope: InboundFrame.Envelope, from url: URL, over socket: URLSessionWebSocketTask
  ) {
    let disposition =
      onMessage?(envelope.ciphertext, "relay:\(host(url))") ?? .retryAfterRestart
    // Delete only after the session layer confirms both message and ratchet are durable.
    if Self.shouldAcknowledge(disposition) {
      send(socket, ["type": "ack", "id": envelope.id])
    }
  }

  static func shouldAcknowledge(_ disposition: TransportMessageDisposition) -> Bool {
    disposition == .consumed
  }

  private func authenticate(_ socket: URLSessionWebSocketTask) async throws {
    send(socket, ["type": "subscribe", "mailbox": mailboxHex])
    let challenge = try await receive(socket)
    guard challenge["type"] as? String == "challenge",
      let nonceB64 = challenge["nonce"] as? String,
      let nonce = Data(base64Encoded: nonceB64),
      let signature = sign(nonce)
    else { throw RelayError.handshake }
    send(socket, ["type": "auth", "signature": signature.base64EncodedString()])
    let result = try await receive(socket)
    guard result["type"] as? String == "ok" else { throw RelayError.handshake }
    if let token = pushToken {
      send(socket, ["type": "register_push", "token": token])
    }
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

  private func negotiateProtocol(with socket: URLSessionWebSocketTask) async throws {
    send(
      socket,
      [
        "type": "hello",
        "min_protocol_version": Self.minimumProtocolVersion,
        "max_protocol_version": Self.maximumProtocolVersion,
      ])
    let result = try await receive(socket)
    guard result["type"] as? String == "compatible",
      let selected = result["protocol_version"] as? Int,
      (Self.minimumProtocolVersion...Self.maximumProtocolVersion).contains(selected)
    else {
      if result["type"] as? String == "incompatible" { throw RelayError.incompatible }
      throw RelayError.handshake
    }
  }

  private func receive(_ socket: URLSessionWebSocketTask) async throws -> [String: Any] {
    switch try await socket.receive() {
    case .string(let text):
      guard let data = text.data(using: .utf8),
        let object = try JSONSerialization.jsonObject(with: data) as? [String: Any]
      else { throw RelayError.protocolError }
      return object
    case .data(let data):
      guard let object = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
        throw RelayError.protocolError
      }
      return object
    @unknown default:
      throw RelayError.protocolError
    }
  }

  private func refreshLinkState() {
    guard isEnabled else {
      onlineRelayHosts = []
      readyRelayURLs = []
      linkState = .disabled
      return
    }
    onlineRelayHosts = myRelays.compactMap { connections[$0]?.ready == true ? host($0) : nil }
    readyRelayURLs = Set(
      connections.filter { $0.value.ready && $0.value.socket != nil }.map(\.key))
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

  private func host(_ url: URL) -> String { url.host ?? url.absoluteString }

  private func markIncompatible(_ url: URL) {
    guard incompatibleRelayURLs.insert(url).inserted else { return }
    onCompatibilityChange?(incompatibleRelayURLs)
  }

  private func markCompatible(_ url: URL) {
    guard incompatibleRelayURLs.remove(url) != nil else { return }
    onCompatibilityChange?(incompatibleRelayURLs)
  }

  func note(_ event: DiagnosticEvent) {
    DiagnosticLog.record(event, in: &log, limit: 100)
  }

  static func hex(_ data: Data) -> String {
    data.map { String(format: "%02x", $0) }.joined()
  }
}
