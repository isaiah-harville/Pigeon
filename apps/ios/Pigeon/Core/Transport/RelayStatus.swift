import Foundation
import PigeonClientSDK

/// The user's relays as one line of status.
enum RelayLinkState: Equatable {
  case disabled
  case connecting
  case online
  case failed
  case incompatible
}

/// Why a relay the user enabled is not carrying messages, and what they can do.
nonisolated enum RelayProblem: Equatable, Sendable {
  case unreachable
  case incompatible
  /// Its TLS cannot agree on a post-quantum key, which Pigeon requires.
  case needsPostQuantumTLS
  /// Its certificate expired, or this device does not trust who issued it.
  case untrustedCertificate
  /// Earlier versions signed in to it with a username and password in its URL.
  case signInRemoved

  /// The key exchange the engine names when a relay's TLS cannot do it.
  private static let requiredKeyExchange = "X25519MLKEM768"

  /// How the engine begins every reason that is about a certificate.
  private static let refusedCertificate = "certificate refused: "

  init(engineReason: String) {
    if engineReason.hasPrefix(Self.refusedCertificate) {
      self = .untrustedCertificate
    } else if engineReason.contains(Self.requiredKeyExchange) {
      self = .needsPostQuantumTLS
    } else {
      self = .unreachable
    }
  }

  init(_ error: any Error) {
    guard case MessagingError.Relay(let message) = error else {
      self = .unreachable
      return
    }
    self.init(engineReason: message)
  }

  var label: String {
    switch self {
    case .unreachable: "offline"
    case .incompatible: "Incompatible"
    case .needsPostQuantumTLS: "Update TLS"
    case .untrustedCertificate: "Certificate refused"
    case .signInRemoved: "Sign-in removed"
    }
  }

  /// Nil when the label says all there is to say.
  var advice: String? {
    switch self {
    case .unreachable: nil
    case .incompatible:
      "This relay and this version of Pigeon can't talk to each other. Update Pigeon, or ask "
        + "whoever runs the relay to update it."
    case .needsPostQuantumTLS:
      "This relay's TLS is too old for Pigeon, so no messages arrive through it. Ask whoever "
        + "runs it to turn on X25519MLKEM768 key exchange (OpenSSL 3.5 or newer), or use "
        + "another relay."
    case .untrustedCertificate:
      "Pigeon can't verify this relay's TLS certificate, so no messages arrive through it. Ask "
        + "whoever runs it to renew the certificate. If the relay has a private certificate "
        + "authority, install and trust its root certificate on this device. You can also use "
        + "another relay."
    case .signInRemoved:
      "You saved this relay with a username and password. Pigeon no longer sends them, so the "
        + "relay may refuse to connect. Ask whoever runs it to allow connections without a "
        + "password, or use another relay."
    }
  }
}
