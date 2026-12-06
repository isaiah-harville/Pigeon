import Foundation

enum RelayError: Error {
  case handshake
  case incompatible
  case protocolError
  case timeout
}

extension RelayTransport {

  nonisolated static let minimumProtocolVersion = MailboxProtocol.minimumVersion
  nonisolated static let maximumProtocolVersion = MailboxProtocol.version

  struct RelayInfo: Equatable, Sendable {
    enum Compatibility: Equatable, Sendable {
      case compatible
      case updateRelay
      case updateApp
      case incompatible
    }

    let relayVersion: String?
    let minimumProtocolVersion: Int?
    let maximumProtocolVersion: Int?
    let selectedProtocolVersion: Int?
    let compatibility: Compatibility
  }

  nonisolated private struct HelloResponse: Decodable, Sendable {
    let type: String
    let protocolVersion: Int?
    let relayVersion: String?
    let minimumProtocolVersion: Int?
    let maximumProtocolVersion: Int?

    private enum CodingKeys: String, CodingKey {
      case type
      case protocolVersion = "protocol_version"
      case relayVersion = "relay_version"
      case minimumProtocolVersion = "min_protocol_version"
      case maximumProtocolVersion = "max_protocol_version"
    }
  }

  nonisolated static func relayInfo(from message: [String: Any]) -> RelayInfo? {
    guard JSONSerialization.isValidJSONObject(message),
      let data = try? JSONSerialization.data(withJSONObject: message),
      let response = try? JSONDecoder().decode(HelloResponse.self, from: data)
    else { return nil }
    let relayVersion = sanitizedRelayVersion(response.relayVersion)
    switch response.type {
    case "compatible":
      guard let selected = response.protocolVersion,
        (minimumProtocolVersion...maximumProtocolVersion).contains(selected)
      else { return nil }
      let range = protocolRange(from: response)
      if let range, !range.contains(selected) { return nil }
      return RelayInfo(
        relayVersion: relayVersion,
        minimumProtocolVersion: range?.lowerBound,
        maximumProtocolVersion: range?.upperBound,
        selectedProtocolVersion: selected,
        compatibility: .compatible)
    case "incompatible":
      guard let range = protocolRange(from: response) else { return nil }
      let compatibility: RelayInfo.Compatibility
      if range.upperBound < minimumProtocolVersion {
        compatibility = .updateRelay
      } else if range.lowerBound > maximumProtocolVersion {
        compatibility = .updateApp
      } else {
        compatibility = .incompatible
      }
      return RelayInfo(
        relayVersion: relayVersion,
        minimumProtocolVersion: range.lowerBound,
        maximumProtocolVersion: range.upperBound,
        selectedProtocolVersion: nil,
        compatibility: compatibility)
    default:
      return nil
    }
  }

  nonisolated static func helloMessage() throws -> URLSessionWebSocketTask.Message {
    let data = try JSONSerialization.data(withJSONObject: MailboxProtocol.helloFrame())
    guard let text = String(data: data, encoding: .utf8) else {
      throw RelayError.protocolError
    }
    return .string(text)
  }

  nonisolated private static func protocolRange(
    from response: HelloResponse
  ) -> ClosedRange<Int>? {
    guard let minimum = response.minimumProtocolVersion,
      let maximum = response.maximumProtocolVersion,
      minimum >= 0, minimum <= maximum
    else { return nil }
    return minimum...maximum
  }

  nonisolated private static func sanitizedRelayVersion(_ version: String?) -> String? {
    guard let version, !version.isEmpty, version.count <= 64,
      version.unicodeScalars.allSatisfy({ !CharacterSet.controlCharacters.contains($0) })
    else { return nil }
    return version
  }

  static func advertisedRelays(configured: [URL], excluding incompatible: Set<URL>) -> [URL] {
    configured.filter { !incompatible.contains($0) }
  }

  static func retainedIncompatibleRelays(current: Set<URL>, wanted: [URL]) -> Set<URL> {
    current.intersection(wanted)
  }

  static func deliveryTargets(advertised: [URL]) -> [URL] {
    deliveryTargets(preferred: nil, advertised: advertised)
  }

  static func deliveryTargets(preferred: URL?, advertised: [URL]) -> [URL] {
    guard let preferred, advertised.contains(preferred) else { return advertised }
    return [preferred] + advertised.filter { $0 != preferred }
  }

  static func wantedConnections(myRelays: [URL], contactRelays: [URL]) -> [URL] {
    var wanted: [URL] = []
    for url in myRelays + contactRelays where !wanted.contains(url) { wanted.append(url) }
    return wanted
  }

  enum InboundFrame: Equatable {
    case envelope(Envelope)
    /// A live publish's ciphertext. The relay never stored it, so it has no id
    /// and is never acknowledged.
    case signal(Data)
    case published(requestID: String)
    case error(message: String, requestID: String?)
    case pushUnregistered
    case ignored

    struct Envelope: Equatable {
      let id: String
      let ciphertext: Data
    }
  }

  static func classifyInbound(_ message: [String: Any]) -> InboundFrame {
    switch message["type"] as? String {
    case "envelope":
      guard let id = message["id"] as? String,
        let ciphertextB64 = message["ciphertext"] as? String,
        let data = Data(base64Encoded: ciphertextB64)
      else { return .ignored }
      return .envelope(InboundFrame.Envelope(id: id, ciphertext: data))
    case "signal":
      guard let text = message["ciphertext"] as? String,
        let data = Data(base64Encoded: text), !data.isEmpty
      else { return .ignored }
      return .signal(data)
    case "error":
      return .error(
        message: message["message"] as? String ?? "error",
        requestID: message["request_id"] as? String)
    case "published":
      guard let requestID = message["request_id"] as? String else { return .ignored }
      return .published(requestID: requestID)
    case "ok" where message["detail"] as? String == MailboxProtocol.pushUnregisteredDetail:
      return .pushUnregistered
    default:
      return .ignored
    }
  }

  /// `sendPing` has no pong timeout, so the ping races a bounded sleep to detect
  /// half-open sockets.
  nonisolated static func isAlive(_ socket: URLSessionWebSocketTask) async -> Bool {
    await withTaskGroup(of: Bool.self) { group in
      group.addTask {
        await withCheckedContinuation { continuation in
          socket.sendPing { continuation.resume(returning: $0 == nil) }
        }
      }
      group.addTask {
        try? await Task.sleep(for: .seconds(8))
        return false
      }
      let alive = await group.next() ?? false
      group.cancelAll()
      return alive
    }
  }
}
