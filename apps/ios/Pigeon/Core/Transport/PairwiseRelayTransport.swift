import CryptoKit
import Foundation
import PigeonFFI

struct PairwiseRelayEffect: Equatable {
  static let requestIDDomain = Data("pigeon/mailbox-request-id/v1".utf8)

  let id: String
  let recipient: Data
  let payload: Data
  var delivery: PigeonCoreOutboundDelivery
  /// The `request_id` its `publish` carries, derived as
  /// `pigeon_client::route::relay_request_id` does: hex SHA-256 over a domain
  /// string, the recipient, and the payload. The relay holds all three, so the
  /// id tells it nothing, unlike a core item id, which can be a digest of a
  /// KeyPackage or group id. It is the same on every retry of an item.
  let requestID: String

  init(id: String, recipient: Data, payload: Data, delivery: PigeonCoreOutboundDelivery) {
    self.id = id
    self.recipient = recipient
    self.payload = payload
    self.delivery = delivery
    requestID = Data(SHA256.hash(data: Self.requestIDDomain + recipient + payload)).hexEncoded
  }
}

/// Nothing leaves the queue until the core durably acknowledges the relay's
/// receipt.
struct PairwiseRelayDeliveryQueue {
  static let window = 16
  static let maximumRefusalBackoff: Duration = .seconds(300)
  static let settledMemory = 4 * window

  private struct Parked {
    let effect: PairwiseRelayEffect
    let retryAt: ContinuousClock.Instant
  }

  private var queued: [PairwiseRelayEffect] = []
  private var parked: [Parked] = []
  private var refusals: [String: Int] = [:]
  private var settled: [String] = []
  private(set) var inFlight: [(effect: PairwiseRelayEffect, sentAt: ContinuousClock.Instant)] = []

  var isEmpty: Bool { queued.isEmpty && parked.isEmpty && inFlight.isEmpty }

  var oldestInFlight: ContinuousClock.Instant? { inFlight.map(\.sentAt).min() }

  mutating func reconcile(_ desired: [PairwiseRelayEffect]) {
    let desiredIDs = Set(desired.map(\.id))
    queued.removeAll { !desiredIDs.contains($0.id) }
    parked.removeAll { !desiredIDs.contains($0.effect.id) }
    settle(inFlight.filter { !desiredIDs.contains($0.effect.id) })
    inFlight.removeAll { !desiredIDs.contains($0.effect.id) }
    refusals = refusals.filter { desiredIDs.contains($0.key) }
    let known = Set(queued.map(\.id))
      .union(parked.map(\.effect.id))
      .union(inFlight.map(\.effect.id))
    queued.append(contentsOf: desired.filter { !known.contains($0.id) })
  }

  mutating func next(now: ContinuousClock.Instant) -> PairwiseRelayEffect? {
    guard inFlight.count < Self.window else { return nil }
    let effect: PairwiseRelayEffect
    if let index = parked.firstIndex(where: { $0.retryAt <= now }) {
      effect = parked.remove(at: index).effect
    } else if !queued.isEmpty {
      effect = queued.removeFirst()
    } else {
      return nil
    }
    inFlight.append((effect, now))
    return effect
  }

  /// The item a relay receipt confirms. A receipt without a request id names
  /// one only while exactly one deposit is in flight, so it can never confirm
  /// the wrong item.
  func inFlightID(requestID: String?) -> String? {
    guard let requestID else { return inFlight.count == 1 ? inFlight[0].effect.id : nil }
    return inFlight.first { $0.effect.requestID == requestID }?.effect.id
  }

  /// Whether `requestID` names a deposit this queue stopped waiting on: the
  /// core acknowledged it, often on another relay's receipt, so a late answer
  /// for it from this relay changes nothing.
  func hasSettled(requestID: String) -> Bool {
    settled.contains(requestID)
  }

  /// Forgets an item the core acknowledged. Acknowledging reconciles the
  /// queue, so the item may already be gone.
  mutating func confirm(id: String) {
    settle(inFlight.filter { $0.effect.id == id })
    inFlight.removeAll { $0.effect.id == id }
    refusals[id] = nil
  }

  private mutating func settle(
    _ deposits: [(effect: PairwiseRelayEffect, sentAt: ContinuousClock.Instant)]
  ) {
    settled.append(contentsOf: deposits.map(\.effect.requestID))
    settled.removeFirst(max(0, settled.count - Self.settledMemory))
  }

  /// A live publish is sent once and never retried, so its receipt or
  /// refusal changes nothing.
  mutating func sentLive(requestID: String) {
    settled.append(requestID)
    settled.removeFirst(max(0, settled.count - Self.settledMemory))
  }

  mutating func refuse(requestID: String, now: ContinuousClock.Instant) -> Bool {
    guard let index = inFlight.firstIndex(where: { $0.effect.requestID == requestID }) else {
      return false
    }
    let effect = inFlight.remove(at: index).effect
    let attempts = (refusals[effect.id] ?? 0) + 1
    refusals[effect.id] = attempts
    let backoff = min(
      Duration.seconds(1 << min(attempts - 1, 16)), Self.maximumRefusalBackoff)
    parked.append(Parked(effect: effect, retryAt: now + backoff))
    return true
  }

  mutating func retryInFlight() {
    queued.insert(contentsOf: inFlight.map(\.effect), at: 0)
    inFlight.removeAll()
  }
}

/// Puts the core's pending 1:1 items in their recipients' mailboxes.
@MainActor
protocol PairwiseDepositing: AnyObject {
  /// Told each item a relay has stored. False when that could not be saved.
  var onEffectDelivered: ((String) -> Bool)? { get set }
  /// The relays on the latest card of the contact with a member id.
  var cardRelays: (Data) -> [URL] { get set }

  func reconfigure(snapshot: PigeonCoreSnapshot)
  func disconnect()
}

/// Publishes 1:1 items only on connections of its own that never authenticate
/// a mailbox, so a relay cannot tie a deposit to the sender's mailbox, even on
/// a relay both users read.
@MainActor
final class PairwiseRelayTransport: PairwiseDepositing {
  /// How long a relay's connection stays open after a live item for it, so
  /// the next typing signal finds it open.
  static let liveLinger: Duration = .seconds(120)

  var onEffectDelivered: ((String) -> Bool)?
  var cardRelays: (Data) -> [URL] = { _ in [] }

  private let session: URLSession
  private var connections: [URL: Connection] = [:]
  /// Live items sent or retired, so a later snapshot never sends them late.
  private var spentLive: Set<String> = []
  /// Spent live items the core has not yet taken as delivered.
  private var unacknowledgedLive: Set<String> = []
  /// Relays kept open after a live item, until each deadline.
  private var liveUntil: [URL: ContinuousClock.Instant] = [:]

  private final class Connection {
    let url: URL
    var queue = PairwiseRelayDeliveryQueue()
    var socket: URLSessionWebSocketTask?
    var supervisor: Task<Void, Never>?
    var watchdog: Task<Void, Never>?
    var writes: Task<Void, Never>?
    var ready = false
    /// The relay negotiated mailbox protocol 6.
    var quietAndLive = false

    var link: RelayLink { ready ? .open(quietAndLive: quietAndLive) : .closed }
    var lastPing = ContinuousClock.now

    init(url: URL) { self.url = url }
  }

  convenience init() {
    self.init(session: .shared)
  }

  init(session: URLSession) {
    self.session = session
  }

  /// The relays this transport holds a connection to.
  var openRelays: Set<URL> { Set(connections.keys) }

  func disconnect() {
    for connection in connections.values { stop(connection) }
    connections.removeAll()
    liveUntil.removeAll()
  }

  func reconfigure(snapshot: PigeonCoreSnapshot) {
    let effectsByRelay = Self.deposits(for: snapshot, cardRelays: cardRelays)
    let storedByRelay = effectsByRelay.compactMapValues { effects in
      let stored = effects.filter { $0.delivery != .live }
      return stored.isEmpty ? nil : stored
    }
    sendLive(effectsByRelay, pending: Set(snapshot.pendingOutbound.map(\.id)))
    let now = ContinuousClock.now
    liveUntil = liveUntil.filter { $0.value > now }
    let wanted = Set(storedByRelay.keys).union(liveUntil.keys)
    for (url, connection) in connections where !wanted.contains(url) {
      stop(connection)
      connections[url] = nil
    }
    for url in wanted {
      let connection: Connection
      if let existing = connections[url] {
        connection = existing
      } else {
        connection = Connection(url: url)
        connections[url] = connection
        start(connection)
      }
      connection.queue.reconcile(storedByRelay[url] ?? [])
      sendNext(connection)
    }
  }

  /// A live item goes out once, on every relay this transport has a protocol 6
  /// connection open to now, and is dropped on the rest. Either way the core
  /// takes it as delivered, so it never waits for a later connection. Each
  /// relay it was for then stays open for `liveLinger`, so the next one goes
  /// out.
  private func sendLive(_ effectsByRelay: [URL: [PairwiseRelayEffect]], pending: Set<String>) {
    spentLive.formIntersection(pending)
    unacknowledgedLive.formIntersection(pending)
    var spent: Set<String> = []
    let lingerUntil = ContinuousClock.now + Self.liveLinger
    for (url, effects) in effectsByRelay {
      for effect in effects where effect.delivery == .live && !spentLive.contains(effect.id) {
        if let connection = connections[url],
          RelayDelivery(effect.delivery, over: connection.link) == .live
        {
          connection.queue.sentLive(requestID: effect.requestID)
          publish(effect, delivery: .live, on: connection)
        }
        liveUntil[url] = lingerUntil
        spent.insert(effect.id)
      }
    }
    spentLive.formUnion(spent)
    unacknowledgedLive.formUnion(spent)
    acknowledgeSpentLive()
  }

  private func acknowledgeSpentLive() {
    for id in unacknowledgedLive.sorted() where unacknowledgedLive.contains(id) {
      if onEffectDelivered?(id) == true { unacknowledgedLive.remove(id) }
    }
  }
}

extension PairwiseRelayTransport {
  static let receiptTimeout: Duration = .seconds(20)
  static let watchdogInterval: Duration = .seconds(5)
  static let pingInterval: Duration = .seconds(30)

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
          self.reset(connection)
          try? await Task.sleep(for: .seconds(min(backoff, 30)))
          backoff = min(backoff * 2, 30)
        }
      }
    }
    connection.watchdog = Task { [weak self, weak connection] in
      while !Task.isCancelled {
        try? await Task.sleep(for: Self.watchdogInterval)
        guard let self, let connection, !Task.isCancelled else { return }
        self.inspect(connection)
      }
    }
  }

  private func stop(_ connection: Connection) {
    connection.supervisor?.cancel()
    connection.watchdog?.cancel()
    connection.writes?.cancel()
    connection.socket?.cancel(with: .goingAway, reason: nil)
  }

  private func reset(_ connection: Connection) {
    connection.ready = false
    connection.quietAndLive = false
    connection.queue.retryInFlight()
    connection.writes?.cancel()
    connection.writes = nil
    connection.socket?.cancel(with: .goingAway, reason: nil)
  }

  private func inspect(_ connection: Connection) {
    let now = ContinuousClock.now
    if connection.queue.isEmpty, let until = liveUntil[connection.url], until <= now {
      stop(connection)
      connections[connection.url] = nil
      liveUntil[connection.url] = nil
      return
    }
    guard connection.ready, let socket = connection.socket else { return }
    if let oldest = connection.queue.oldestInFlight, now - oldest > Self.receiptTimeout {
      socket.cancel(with: .goingAway, reason: nil)
      return
    }
    if now - connection.lastPing >= Self.pingInterval {
      connection.lastPing = now
      socket.sendPing { error in
        if error != nil { socket.cancel(with: .goingAway, reason: nil) }
      }
    }
    sendNext(connection)
  }

  private func serve(_ connection: Connection) async throws {
    let socket = session.webSocketTask(with: connection.url)
    connection.socket = socket
    socket.resume()
    try await RelaySocket.send(PairwiseRelayProtocol.hello(), over: socket)
    guard let info = RelayTransport.relayInfo(from: try await receive(over: socket)),
      info.compatibility == .compatible, let selected = info.selectedProtocolVersion
    else {
      throw RelayError.incompatible
    }
    connection.quietAndLive = selected >= MailboxProtocol.version
    connection.ready = true
    connection.lastPing = .now
    sendNext(connection)

    while !Task.isCancelled {
      switch PairwiseRelayProtocol.classify(try await receive(over: socket)) {
      case .published(let requestID):
        if let id = connection.queue.inFlightID(requestID: requestID) {
          guard onEffectDelivered?(id) == true else { throw RelayError.protocolError }
          connection.queue.confirm(id: id)
        } else if requestID.map(connection.queue.hasSettled) != true {
          throw RelayError.protocolError
        }
        sendNext(connection)
      case .refused(let requestID):
        guard let requestID,
          connection.queue.refuse(requestID: requestID, now: .now)
            || connection.queue.hasSettled(requestID: requestID)
        else {
          throw RelayError.protocolError
        }
        sendNext(connection)
      case .ignored:
        break
      }
    }
  }

  private func sendNext(_ connection: Connection) {
    guard connection.ready, connection.socket != nil else { return }
    while let effect = connection.queue.next(now: .now) {
      let delivery = RelayDelivery(effect.delivery, over: connection.link)
      publish(effect, delivery: delivery == .storeQuietly ? .quiet : nil, on: connection)
    }
  }

  private func publish(
    _ effect: PairwiseRelayEffect, delivery: MailboxProtocol.Delivery?, on connection: Connection
  ) {
    guard let socket = connection.socket else { return }
    let previous = connection.writes
    connection.writes = Task { [weak connection] in
      await previous?.value
      guard !Task.isCancelled else { return }
      do {
        let data = try PairwiseRelayProtocol.publish(
          recipient: effect.recipient, payload: effect.payload, requestID: effect.requestID,
          delivery: delivery)
        try await RelaySocket.send(data, over: socket)
      } catch {
        connection?.socket?.cancel(with: .internalServerError, reason: nil)
      }
    }
  }

  private func receive(over socket: URLSessionWebSocketTask) async throws -> [String: Any] {
    try RelaySocket.object(
      from: await RelaySocket.receive(over: socket),
      maximumBytes: MailboxProtocol.maximumFrameBytes)
  }
}
