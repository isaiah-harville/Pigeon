import Foundation
import Network

extension RelayTransport {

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
    note(.networkRestored)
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
  /// frame. Offline relays must expire stale registrations server-side.
  func unregisterPushForCleanSlate() async {
    guard let token = pushToken else { return }
    pushToken = nil
    for connection in connections.values where connection.authenticate && connection.ready {
      guard let socket = connection.socket,
        let data = try? JSONSerialization.data(
          withJSONObject: ["type": "unregister_push", "token": token]),
        let text = String(bytes: data, encoding: .utf8)
      else { continue }
      try? await socket.send(.string(text))
    }
  }

  func setPushToken(_ token: String?) {
    let old = pushToken
    guard old != token else { return }
    pushToken = token
    for connection in connections.values where connection.authenticate && connection.ready {
      guard let socket = connection.socket else { continue }
      if let old { send(socket, ["type": "unregister_push", "token": old]) }
      if let token { send(socket, ["type": "register_push", "token": token]) }
    }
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
    let ready = targets.filter { connections[$0]?.ready == true && connections[$0]?.socket != nil }
    guard !ready.isEmpty else { return false }

    let chosen: [URL]
    if let preferred, ready.contains(preferred) {
      chosen = [preferred]
    } else {
      chosen = ready
    }

    let ciphertext = deposit.message.base64EncodedString()
    let recipientHex = Self.hex(deposit.recipient)
    var published = false
    for url in chosen {
      guard let socket = connections[url]?.socket else { continue }
      send(
        socket,
        [
          "type": "publish", "recipient": recipientHex,
          "ciphertext": ciphertext, "request_id": deposit.requestID,
        ])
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
