import Foundation
import PigeonFFI

enum GroupRelayProtocol {
  /// Protocol 10 adds quiet appends and `signal` frames.
  nonisolated static let minimumVersion = 9
  nonisolated static let version = 10
  nonisolated static let versions = minimumVersion...version
  nonisolated private static let identifierBytes = 32

  /// The relay's largest group frame (`MAX_GROUP_FRAME_BYTES`): a base64 MLS
  /// object of up to 4 MiB plus a 256 KiB envelope, and 64 KiB of JSON.
  nonisolated static let maximumFrameBytes = (4 * 1024 * 1024 + 256 * 1024 + 2) / 3 * 4 + 64 * 1024

  nonisolated static func hello() throws -> Data {
    try encode([
      "type": "hello",
      "min_protocol_version": minimumVersion,
      "max_protocol_version": version,
    ])
  }

  nonisolated static func register(_ registration: PigeonGroupRelayRegistration) throws -> Data {
    try register(registration, admissionSolution: nil)
  }

  nonisolated static func register(
    _ registration: PigeonGroupRelayRegistration, admissionSolution: Data?
  ) throws -> Data {
    var object: [String: Any] = [
      "type": "register",
      "coordination_id": registration.coordinationID.hexEncoded,
      "authorization_generation": registration.authorizationGeneration,
      "permanent_controller_public_key": registration.permanentControllerPublicKey.hexEncoded,
      "capabilities": registration.capabilities.map(capabilityObject),
      "signature": registration.signature.base64EncodedString(),
    ]
    if let admissionSolution {
      guard admissionSolution.count == 8 else { throw RelayError.protocolError }
      object["admission_solution"] = admissionSolution.base64EncodedString()
    }
    return try encode(object)
  }

  nonisolated static func authenticate(coordinationID: Data, capabilityID: Data) throws -> Data {
    guard coordinationID.count == identifierBytes, capabilityID.count == identifierBytes else {
      throw RelayError.protocolError
    }
    return try encode([
      "type": "authenticate",
      "coordination_id": coordinationID.hexEncoded,
      "capability_id": capabilityID.hexEncoded,
    ])
  }

  nonisolated static func auth(signature: Data) throws -> Data {
    try encode(["type": "auth", "signature": signature.base64EncodedString()])
  }

  nonisolated static func coordinatorKey() throws -> Data {
    try encode(["type": "coordinator_key"])
  }

  nonisolated static func action(_ action: PigeonCoreRelayAction) throws -> Data {
    switch action {
    case .append(let value):
      return try append(value.ciphertext, quiet: false)
    case .registration(let value):
      return try register(value)
    case .control(let value):
      return try control(value)
    case .coordinatorSubmission(let value):
      return try encode([
        "type": "coordinator_submit", "claimed_base_epoch": value.claimedBaseEpoch,
        "candidate": value.candidate.base64EncodedString(),
      ])
    case .coordinatorFetch:
      throw RelayError.protocolError
    case .welcomeDeposit(let value):
      return try encode([
        "type": "deposit_welcome", "locator": value.locator.hexEncoded,
        "welcome": value.welcome.base64EncodedString(), "readers": value.readers,
      ])
    }
  }

  /// An entry for the group log. A quiet one, on protocol 10, wakes the
  /// group's open readers but sends no push.
  nonisolated static func append(_ ciphertext: Data, quiet: Bool) throws -> Data {
    var object: [String: Any] = ["type": "append", "ciphertext": ciphertext.base64EncodedString()]
    if quiet { object["quiet"] = true }
    return try encode(object)
  }

  /// A live item on protocol 10: the relay hands it to the group's other open
  /// readers and never stores it.
  nonisolated static func signal(_ ciphertext: Data) throws -> Data {
    try encode(["type": "signal", "ciphertext": ciphertext.base64EncodedString()])
  }

  nonisolated static func fetchWelcome(locator: Data) throws -> Data {
    guard locator.count == identifierBytes else { throw RelayError.protocolError }
    return try encode(["type": "fetch_welcome", "locator": locator.hexEncoded])
  }

  nonisolated static func fetch(after cursor: UInt64) throws -> Data {
    try encode(["type": "fetch", "after_cursor": cursor])
  }

  nonisolated static func advance(to sequence: UInt64) throws -> Data {
    try encode(["type": "advance", "sequence": sequence])
  }

  nonisolated static func coordinatorFetch(after sequence: UInt64) throws -> Data {
    try encode(["type": "coordinator_fetch", "after_sequence": sequence])
  }

  nonisolated private static func control(_ value: PigeonGroupRelayControl) throws -> Data {
    switch value.kind {
    case .replaceAll:
      return try encode([
        "type": "replace_capabilities",
        "expected_generation": value.expectedGeneration,
        "new_generation": value.newGeneration,
        "permanent_controller_public_key": value.permanentControllerPublicKey.hexEncoded,
        "capabilities": value.capabilities.map(capabilityObject),
      ])
    case .revokeAll:
      return try encode([
        "type": "revoke_group",
        "expected_generation": value.expectedGeneration,
      ])
    case .unspecified, .unknown:
      throw RelayError.protocolError
    }
  }

  nonisolated private static func capabilityObject(
    _ value: PigeonGroupRelayCapability
  ) -> [String: Any] {
    [
      "capability_id": value.capabilityID.hexEncoded,
      "public_key": value.publicKey.hexEncoded,
      "can_append": value.canAppend,
      "can_read": value.canRead,
      "can_control": value.canControl,
    ]
  }

  nonisolated private static func encode(_ object: [String: Any]) throws -> Data {
    guard JSONSerialization.isValidJSONObject(object) else { throw RelayError.protocolError }
    return try JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])
  }

}
