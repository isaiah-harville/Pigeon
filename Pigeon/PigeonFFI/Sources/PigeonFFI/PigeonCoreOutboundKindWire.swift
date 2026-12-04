import Foundation

extension PigeonCoreOutboundKind {
  init(proto: Pigeon_Wire_V1_OutboundKind) {
    switch proto {
    case .unspecified: self = .unspecified
    case .pairwise: self = .pairwise
    case .groupMessage: self = .groupMessage
    case .groupCoordinator: self = .groupCoordinator
    case .groupJoinRequest: self = .groupJoinRequest
    case .mesh: self = .mesh
    case .groupJoinMaterial: self = .groupJoinMaterial
    case .groupWelcome: self = .groupWelcome
    case .groupRelayRegistration: self = .groupRelayRegistration
    case .groupRelayControl: self = .groupRelayControl
    case .groupLeaveProposal: self = .groupLeaveProposal
    case .groupInviteRequest: self = .groupInviteRequest
    case .groupInviteReply: self = .groupInviteReply
    case .groupInviteMaterial: self = .groupInviteMaterial
    case .groupWelcomeDrop: self = .groupWelcomeDrop
    case .groupWelcomeFetch: self = .groupWelcomeFetch
    case .UNRECOGNIZED(let raw): self = .unknown(raw)
    }
  }

  func proto() throws -> Pigeon_Wire_V1_OutboundKind {
    switch self {
    case .unspecified: return .unspecified
    case .pairwise: return .pairwise
    case .groupMessage: return .groupMessage
    case .groupCoordinator: return .groupCoordinator
    case .groupJoinRequest: return .groupJoinRequest
    case .mesh: return .mesh
    case .groupJoinMaterial: return .groupJoinMaterial
    case .groupWelcome: return .groupWelcome
    case .groupRelayRegistration: return .groupRelayRegistration
    case .groupRelayControl: return .groupRelayControl
    case .groupLeaveProposal: return .groupLeaveProposal
    case .groupInviteRequest: return .groupInviteRequest
    case .groupInviteReply: return .groupInviteReply
    case .groupInviteMaterial: return .groupInviteMaterial
    case .groupWelcomeDrop: return .groupWelcomeDrop
    case .groupWelcomeFetch: return .groupWelcomeFetch
    case .unknown(let raw): throw PigeonCoreWireError.invalidOutboundKind(raw)
    }
  }
}
