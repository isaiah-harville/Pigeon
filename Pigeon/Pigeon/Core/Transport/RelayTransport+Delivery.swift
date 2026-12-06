import Foundation
import Network

extension RelayTransport {

  /// Sends a live `publish` on the open connection to `url` when it speaks
  /// mailbox protocol 6. A live publish is never retried, so the relay's
  /// answer to it changes nothing.
  func publishLive(_ frame: [String: Any], to url: URL) -> Bool {
    guard isEnabled, canDeposit(to: url), let connection = connections[url],
      connection.quietAndLive, let socket = connection.socket
    else { return false }
    send(socket, frame)
    return true
  }

  func canReach(recipientRelays: [URL]) -> Bool {
    !myRelays.isEmpty && recipientRelays.contains { readyRelayURLs.contains($0) }
  }

  /// Called after unlock. An envelope received while locked was not acked, so
  /// the relay still holds it, and a live socket won't resend it. Resubscribing
  /// pulls the retained copy now that it can be durably consumed and acked.
  func resubscribeOwnRelays() {
    guard isEnabled else { return }
    for (url, connection) in connections where connection.authenticate {
      connection.task?.cancel()
      connection.socket?.cancel(with: .goingAway, reason: nil)
      let fresh = Connection(authenticate: true)
      connections[url] = fresh
      fresh.task = Task { [weak self] in await self?.supervise(url) }
    }
  }
}

extension RelayTransport {

  func startPathMonitor() {
    pathMonitor.pathUpdateHandler = { [weak self] path in
      let available = path.status == .satisfied
      Task { @MainActor [weak self] in self?.handlePathChange(available: available) }
    }
    pathMonitor.start(queue: DispatchQueue(label: "com.isaiah-harville.Pigeon.relay.path"))
  }

  private func handlePathChange(available: Bool) {
    defer { networkAvailable = available }
    guard isEnabled, available, !networkAvailable else { return }
    reconnectStalled()
  }

  private func reconnectStalled() {
    let stalled = connections.filter { !$0.value.ready }.map { ($0.key, $0.value.authenticate) }
    guard !stalled.isEmpty else { return }
    for (url, authenticate) in stalled {
      connections[url]?.task?.cancel()
      connections[url]?.socket?.cancel(with: .goingAway, reason: nil)
      let fresh = Connection(authenticate: authenticate)
      connections[url] = fresh
      fresh.task = Task { [weak self] in await self?.supervise(url) }
    }
  }
}

extension RelayTransport {

  /// A half-open socket otherwise stays ready while deposits vanish. A missed
  /// pong cancels it so `receive()` in `serve` throws and `supervise` reconnects.
  func keepAlive(_ socket: URLSessionWebSocketTask) async {
    while !Task.isCancelled {
      try? await Task.sleep(for: .seconds(15))
      guard !Task.isCancelled else { return }
      if await Self.isAlive(socket) { continue }
      socket.cancel(with: .goingAway, reason: nil)
      return
    }
  }

}

extension RelayTransport {

  /// Awaits each write directly so teardown cannot cancel a queued unregister
  /// frame. The old mailbox cannot authenticate after a clean slate, so
  /// removals still pending for it are dropped and offline relays must expire
  /// stale registrations server-side.
  func unregisterPushForCleanSlate() async {
    let token = pushToken
    pushRegistrations = PushRegistrations()
    pushStore.save(pushRegistrations)
    guard let token else { return }
    for connection in connections.values where connection.authenticate && connection.ready {
      guard let socket = connection.socket,
        let data = try? JSONSerialization.data(
          withJSONObject: MailboxProtocol.unregisterPushFrame(token: token)),
        let text = String(bytes: data, encoding: .utf8)
      else { continue }
      connection.unansweredPushRemovals.append(token)
      try? await socket.send(.string(text))
    }
  }

  /// A token that stops being current stays pending at each own relay until
  /// that relay answers its `unregister_push`, across reconnects and relaunch.
  func setPushToken(_ token: String?) {
    let old = pushToken
    guard old != token else { return }
    pushRegistrations.replace(current: token, relays: myRelays)
    pushStore.save(pushRegistrations)
    for (url, connection) in connections where connection.authenticate && connection.ready {
      guard let socket = connection.socket else { continue }
      if let old { requestPushRemoval(of: old, over: connection, socket: socket) }
      if let token, myRelays.contains(url) {
        send(socket, MailboxProtocol.registerPushFrame(token: token))
      }
    }
  }

  /// A dropped relay that is only being drained gets no push registration.
  func syncPushRegistration(
    over connection: Connection, socket: URLSessionWebSocketTask, relay: URL
  ) {
    guard myRelays.contains(relay) else { return }
    for token in pushRegistrations.removals(pendingAt: relay) {
      requestPushRemoval(of: token, over: connection, socket: socket)
    }
    if let token = pushToken {
      send(socket, MailboxProtocol.registerPushFrame(token: token))
    }
  }

  func confirmPushRemoval(over connection: Connection, relay: URL) {
    guard !connection.unansweredPushRemovals.isEmpty else { return }
    let token = connection.unansweredPushRemovals.removeFirst()
    pushRegistrations.confirmRemoval(of: token, at: relay)
    pushStore.save(pushRegistrations)
  }

  private func requestPushRemoval(
    of token: String, over connection: Connection, socket: URLSessionWebSocketTask
  ) {
    connection.unansweredPushRemovals.append(token)
    send(socket, MailboxProtocol.unregisterPushFrame(token: token))
  }
}

extension RelayTransport {

  func broadcast(_ message: Data, to recipient: Data?) {
    guard isEnabled, !myRelays.isEmpty else { return }
    guard let recipient else { return }
    let deposit = DepositQueue.Deposit(
      requestID: UUID().uuidString, recipient: recipient, message: message)
    pendingDeposits.enqueue(deposit)
    unconfirmedDepositCount = pendingDeposits.count
    _ = attemptDeposit(deposit)
    scheduleDepositRetry()
  }

  @discardableResult
  private func attemptDeposit(_ deposit: DepositQueue.Deposit) -> Bool {
    let preferred = preferredRelayForRecipient(deposit.recipient)
    let targets = Self.deliveryTargets(
      preferred: preferred, advertised: relaysForRecipient(deposit.recipient))
    let ready = targets.filter(canDeposit)
    guard !ready.isEmpty else { return false }

    let chosen: [URL]
    if let preferred, ready.contains(preferred) {
      chosen = [preferred]
    } else {
      chosen = ready
    }

    let frame = MailboxProtocol.publishFrame(
      recipient: deposit.recipient, ciphertext: deposit.message, requestID: deposit.requestID,
      delivery: nil)
    var published = false
    for url in chosen {
      guard let socket = connections[url]?.socket else { continue }
      send(socket, frame)
      published = true
    }
    return published
  }

  func flushPendingDeposits() {
    pendingDeposits.flush { attemptDeposit($0) }
    if !pendingDeposits.isEmpty { scheduleDepositRetry() }
  }

  func scheduleDepositRetry() {
    guard depositRetryTask == nil else { return }
    depositRetryTask = Task { [weak self] in
      try? await Task.sleep(for: .seconds(30))
      guard !Task.isCancelled else { return }
      self?.depositRetryTask = nil
      self?.flushPendingDeposits()
    }
  }
}
