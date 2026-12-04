import Foundation
import SwiftProtobuf

public struct PigeonConfirmGroupRelayAuthorization: Equatable, Sendable {
  public let groupID: Data
  public let capabilityID: Data

  public init(groupID: Data, capabilityID: Data) {
    self.groupID = groupID
    self.capabilityID = capabilityID
  }
}

public struct PigeonRecoverGroup: Equatable, Sendable {
  public let recoveryCertificate: Data

  public init(recoveryCertificate: Data) {
    self.recoveryCertificate = recoveryCertificate
  }
}

public struct PigeonBeginGroupRecovery: Equatable, Sendable {
  public let groupID: Data
  public let replacementRelayURL: String
  public let replacementCoordinationID: Data
  public let replacementCoordinatorPublicKey: Data

  public init(
    groupID: Data,
    replacementRelayURL: String,
    replacementCoordinationID: Data,
    replacementCoordinatorPublicKey: Data
  ) {
    self.groupID = groupID
    self.replacementRelayURL = replacementRelayURL
    self.replacementCoordinationID = replacementCoordinationID
    self.replacementCoordinatorPublicKey = replacementCoordinatorPublicKey
  }
}

public enum PigeonCoreRelayAction: Equatable, Sendable {
  case append(PigeonGroupRelayAppend)
  case registration(PigeonGroupRelayRegistration)
  case control(PigeonGroupRelayControl)
  case coordinatorSubmission(PigeonGroupCoordinatorSubmission)
  case coordinatorFetch(PigeonGroupCoordinatorFetch)
  case welcomeDeposit(PigeonGroupWelcomeDeposit)
}

public struct PigeonGroupRelayAppend: Equatable, Sendable {
  public let coordinationID: Data
  public let ciphertext: Data

  public init(coordinationID: Data, ciphertext: Data) {
    self.coordinationID = coordinationID
    self.ciphertext = ciphertext
  }
}

public struct PigeonGroupRelayCapability: Equatable, Sendable {
  public let capabilityID: Data
  public let publicKey: Data
  public let canAppend: Bool
  public let canRead: Bool
  public let canControl: Bool

  public init(
    capabilityID: Data, publicKey: Data, canAppend: Bool, canRead: Bool, canControl: Bool
  ) {
    self.capabilityID = capabilityID
    self.publicKey = publicKey
    self.canAppend = canAppend
    self.canRead = canRead
    self.canControl = canControl
  }
}

public struct PigeonGroupRelayRegistration: Equatable, Sendable {
  public let coordinationID: Data
  public let capabilities: [PigeonGroupRelayCapability]
  public let signature: Data
  public let authorizationGeneration: UInt64
  public let permanentControllerPublicKey: Data

  public init(
    coordinationID: Data,
    capabilities: [PigeonGroupRelayCapability],
    signature: Data, authorizationGeneration: UInt64, permanentControllerPublicKey: Data
  ) {
    self.coordinationID = coordinationID
    self.capabilities = capabilities
    self.signature = signature
    self.authorizationGeneration = authorizationGeneration
    self.permanentControllerPublicKey = permanentControllerPublicKey
  }
}

public enum PigeonGroupRelayControlKind: Equatable, Sendable {
  case unspecified
  case replaceAll
  case revokeAll
  case unknown(Int)
}

public struct PigeonGroupRelayControl: Equatable, Sendable {
  public let coordinationID: Data
  public let kind: PigeonGroupRelayControlKind
  public let publicKey: Data
  public let capabilities: [PigeonGroupRelayCapability]
  public let expectedGeneration: UInt64
  public let newGeneration: UInt64
  public let permanentControllerPublicKey: Data

  public init(
    coordinationID: Data, kind: PigeonGroupRelayControlKind, publicKey: Data,
    capabilities: [PigeonGroupRelayCapability], expectedGeneration: UInt64,
    newGeneration: UInt64, permanentControllerPublicKey: Data
  ) {
    self.coordinationID = coordinationID
    self.kind = kind
    self.publicKey = publicKey
    self.capabilities = capabilities
    self.expectedGeneration = expectedGeneration
    self.newGeneration = newGeneration
    self.permanentControllerPublicKey = permanentControllerPublicKey
  }
}

public struct PigeonGroupCoordinatorSubmission: Equatable, Sendable {
  public let coordinationID: Data
  public let claimedBaseEpoch: UInt64
  public let candidate: Data

  public init(coordinationID: Data, claimedBaseEpoch: UInt64, candidate: Data) {
    self.coordinationID = coordinationID
    self.claimedBaseEpoch = claimedBaseEpoch
    self.candidate = candidate
  }
}

public struct PigeonGroupCoordinatorFetch: Equatable, Sendable {
  public let coordinationID: Data
  public let groupID: Data
  public let fromEpoch: UInt64
  public let throughEpoch: UInt64

  public init(coordinationID: Data, groupID: Data, fromEpoch: UInt64, throughEpoch: UInt64) {
    self.coordinationID = coordinationID
    self.groupID = groupID
    self.fromEpoch = fromEpoch
    self.throughEpoch = throughEpoch
  }
}

public struct PigeonCoordinatorReceipt: Equatable, Sendable {
  public let coordinationID: Data
  public let sequence: UInt64
  public let priorReceiptHash: Data
  public let claimedBaseEpoch: UInt64
  public let entryHash: Data
  public let signature: Data

  public init(
    coordinationID: Data, sequence: UInt64, priorReceiptHash: Data,
    claimedBaseEpoch: UInt64, entryHash: Data, signature: Data
  ) {
    self.coordinationID = coordinationID
    self.sequence = sequence
    self.priorReceiptHash = priorReceiptHash
    self.claimedBaseEpoch = claimedBaseEpoch
    self.entryHash = entryHash
    self.signature = signature
  }
}

extension PigeonApplyInbound {
  public static func coordinatorCandidate(
    receipt: PigeonCoordinatorReceipt,
    candidate: Data,
    requestID: String,
    nowMilliseconds: Int64 = 0
  ) throws -> Self {
    guard receipt.coordinationID.count == 32,
      receipt.priorReceiptHash.count == 32,
      receipt.entryHash.count == 32,
      receipt.signature.count == pigeonSignatureBytes,
      !candidate.isEmpty
    else {
      throw PigeonCoreWireError.malformedRelayAction
    }
    var wireReceipt = Pigeon_Wire_V1_CoordinatorReceipt()
    wireReceipt.version = pigeonCoreProtocolVersion
    wireReceipt.coordinationID = receipt.coordinationID
    wireReceipt.sequence = receipt.sequence
    wireReceipt.priorReceiptHash = receipt.priorReceiptHash
    wireReceipt.claimedBaseEpoch = receipt.claimedBaseEpoch
    wireReceipt.entryHash = receipt.entryHash
    wireReceipt.signature = receipt.signature
    var wireCandidate = Pigeon_Wire_V1_CoordinatorCandidate()
    wireCandidate.receipt = wireReceipt
    wireCandidate.candidate = candidate
    return try Self(
      kind: .groupCoordinator,
      payload: wireCandidate.serializedData(),
      requestID: requestID,
      nowMilliseconds: nowMilliseconds)
  }
}
