import Foundation

/// A contact's encoded version 4 card. Until the chat exists, the core sends a
/// KeyPackage to the card's mailbox and queues what is sent to the contact. An
/// empty `relayURL` uses the card's first relay. `ownRelayURLs` are the relays
/// this device reads its mailbox on; the KeyPackage carries them so a contact
/// who has never seen this device's card can answer.
public struct PigeonRegisterPairwiseContact: Equatable, Sendable {
  public let contactCard: Data
  public let relayURL: String
  public let relationship: PigeonPairwiseRelationship
  public let ownRelayURLs: [String]

  public init(
    contactCard: Data, relayURL: String,
    relationship: PigeonPairwiseRelationship = .contact,
    ownRelayURLs: [String] = []
  ) {
    self.contactCard = contactCard
    self.relayURL = relayURL
    self.relationship = relationship
    self.ownRelayURLs = ownRelayURLs
  }
}

public enum PigeonPairwiseRelationship: Equatable, Sendable {
  case contact
  case outgoingRequest
  case incomingRequest
  case unknown(Int)
}

public struct PigeonPairwiseContactState: Equatable, Sendable {
  /// The contact's ML-DSA-65 root key, empty until the chat exists.
  public let identity: Data
  public let memberID: Data
  public let relationship: PigeonPairwiseRelationship
  public let introductionReceived: Bool
  public let introductionSent: Bool
  /// True once the two-member MLS group exists on this side.
  public let established: Bool
  /// Where the core delivers this contact's chat objects: the card's mailbox
  /// address until the root key is known, then the one derived from it.
  public let mailboxAddress: Data

  public init(
    identity: Data, memberID: Data, relationship: PigeonPairwiseRelationship,
    introductionReceived: Bool, introductionSent: Bool, established: Bool,
    mailboxAddress: Data = Data()
  ) {
    self.identity = identity
    self.memberID = memberID
    self.relationship = relationship
    self.introductionReceived = introductionReceived
    self.introductionSent = introductionSent
    self.established = established
    self.mailboxAddress = mailboxAddress
  }
}

public struct PigeonSetPairwiseRelationship: Equatable, Sendable {
  public let memberID: Data
  public let relationship: PigeonPairwiseRelationship

  public init(memberID: Data, relationship: PigeonPairwiseRelationship) {
    self.memberID = memberID
    self.relationship = relationship
  }
}

/// A typed group control for a contact whose chat exists, named by root key.
/// The core encrypts it in the chat before returning an opaque outbound envelope.
public struct PigeonSendPairwiseControl: Equatable, Sendable {
  public let recipientIdentity: Data
  public let contentKind: PigeonCoreOutboundKind
  public let payload: Data

  public init(
    recipientIdentity: Data,
    contentKind: PigeonCoreOutboundKind,
    payload: Data
  ) {
    self.recipientIdentity = recipientIdentity
    self.contentKind = contentKind
    self.payload = payload
  }
}

extension PigeonCoreOutboundItem {
  /// True for a KeyPackage or Welcome: the objects that open a 1:1 chat. The
  /// core marks them for the relay, so a local-only chat must carry them itself.
  public var opensPairwiseChat: Bool {
    guard kind == .pairwise,
      let envelope = try? Pigeon_Wire_V1_PairwiseEnvelope(serializedBytes: payload)
    else { return false }
    switch envelope.body {
    case .keyPackage, .welcome: return true
    case .message, nil: return false
    }
  }
}

extension PigeonRegisterPairwiseContact {
  func proto() throws -> Pigeon_Wire_V1_RegisterPairwiseContact {
    var body = Pigeon_Wire_V1_RegisterPairwiseContact()
    body.contactCard = contactCard
    body.relayURL = relayURL
    body.relationship = try relationship.proto()
    body.ownRelayUrls = ownRelayURLs
    return body
  }
}

extension PigeonSetPairwiseRelationship {
  func proto() throws -> Pigeon_Wire_V1_SetPairwiseRelationship {
    var body = Pigeon_Wire_V1_SetPairwiseRelationship()
    body.memberID = memberID
    body.relationship = try relationship.proto()
    return body
  }
}

extension PigeonPairwiseRelationship {
  init(proto: Pigeon_Wire_V1_PairwiseRelationship) {
    switch proto {
    case .contact: self = .contact
    case .outgoingRequest: self = .outgoingRequest
    case .incomingRequest: self = .incomingRequest
    case .unspecified: self = .unknown(0)
    case .UNRECOGNIZED(let raw): self = .unknown(raw)
    }
  }

  func proto() throws -> Pigeon_Wire_V1_PairwiseRelationship {
    switch self {
    case .contact: return .contact
    case .outgoingRequest: return .outgoingRequest
    case .incomingRequest: return .incomingRequest
    case .unknown(let raw): throw PigeonCoreWireError.invalidPairwiseRelationship(raw)
    }
  }
}

extension PigeonSendPairwiseControl {
  func proto() throws -> Pigeon_Wire_V1_SendPairwiseControl {
    var body = Pigeon_Wire_V1_SendPairwiseControl()
    body.recipientIdentity = recipientIdentity
    body.contentKind = try contentKind.proto()
    body.payload = payload
    return body
  }
}
