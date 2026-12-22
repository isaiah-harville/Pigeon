import CryptoKit
import Foundation
import PigeonClientSDK
import PigeonFFI

extension SessionManager {
  /// Applies one relay item, which arrived live or through the mailbox spool.
  /// The core takes each envelope once, whichever copy comes first.
  func receive(_ packet: Data) -> TransportMessageDisposition {
    guard let packet = try? MeshPacket(decoding: packet) else { return .consumed }
    return handleInbound(packet.payload)
  }

  func handleInbound(_ data: Data) -> TransportMessageDisposition {
    guard let envelope = try? SessionEnvelope(decoding: data) else { return .consumed }
    if envelope.type == .groupMls { return .consumed }
    guard envelope.recipient == myMailboxAddress else {
      return .consumed
    }
    guard isUnlocked else {
      bufferWhileLocked(data)
      return .retryAfterRestart
    }
    guard isPersistenceHealthy, !isIdentityMoveFrozen else { return .retryAfterRestart }
    guard purgeExpiredIncomingRequests(now: Date()) else { return .retryAfterRestart }
    guard envelope.type == .pairwise else { return .consumed }
    let requestID = "pairwise-\(Data(SHA256.hash(data: data)).hexEncoded)"
    return consumePairwiseMessage(envelope.payload, requestID: requestID)
  }

  func reportScreenshotTaken() {
    guard case .direct(let contactID) = presenter.activeConversation,
      let contact = contacts.first(where: { $0.id == contactID })
    else { return }
    var event = ChatMessage(
      mine: true,
      text: Self.screenshotNotice(mine: true, contactName: contact.displayName),
      pending: true)
    event.system = true
    event.event = .screenshot
    event.transientOutbox = isEphemeral(contact)
    guard record(event, for: contact.id) else { return }
    armDeliveryDeadline(messageID: event.id, contactID: contact.id)
    if canUseCorePairwise(with: contact) { transmit(event, to: contact) }
  }
}
