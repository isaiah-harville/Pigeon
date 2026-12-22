import Foundation
import PigeonClientSDK
import PigeonFFI

/// The last run of the core that versions before 2.6 drove themselves. What
/// only that core can still say goes into history or out to contacts; then it
/// is released, and the import takes its state. 1:1 events stay with it: the
/// engine hands those over again under the same ids and answers them.
@MainActor
struct EngineHandover {
  let session: SessionManager
  let identity: any PlatformIdentity
  let checkpoints: any CheckpointStore

  /// Safe to run again after a crash at any point.
  func run() throws {
    let core: PigeonCoreClient
    do {
      core = try PigeonCoreClient(identity: identity, store: checkpoints)
    } catch PigeonError.UnsupportedVersion {
      // An earlier import already ended this core, and only has to finish.
      return
    }
    let pending = try core.stateSnapshot().pendingEvents
    try session.record(pending.compactMap(SessionManager.GroupHistoryEvent.init))
    try moveLocalChatsToRelays(core)
    guard session.persist() else { throw SessionPersistenceError.unreadableStore }
  }

  /// Versions up to 2.4 could keep a chat on Bluetooth and local Wi-Fi. Their
  /// contact's app keeps sending nearby until it hears that this one does not.
  private func moveLocalChatsToRelays(_ core: PigeonCoreClient) throws {
    for contactID in session.localChatIDs {
      if let contact = session.contacts.first(where: { $0.id == contactID }),
        contact.requestState == .none
      {
        guard try announceRelays(to: contact, through: core) else { continue }
        session.noteChatMovedToRelays(contact)
      }
      session.localChatIDs.remove(contactID)
    }
  }

  /// Returns false when the core refuses to message this contact, which no
  /// retry changes.
  private func announceRelays(to contact: Contact, through core: PigeonCoreClient) throws -> Bool {
    let id = UUID().uuidString
    do {
      _ = try core.execute(
        PigeonCoreCommand(
          id: "send-direct:\(id.lowercased())",
          body: .sendDirectApplication(
            PigeonSendDirectApplication(
              recipientMemberID: contact.id,
              application: PigeonDirectApplication(id: id, body: .transportState(.relay))))))
      return true
    } catch {
      guard TransportMessageDisposition(pairwiseFailure: error) == .consumed else { throw error }
      return false
    }
  }
}

extension SessionManager {
  static let movedToRelaysNotice = "Pigeon no longer delivers nearby. This chat now uses relays."

  /// Messages still waiting for someone nearby go to the contact's relays.
  func noteChatMovedToRelays(_ contact: Contact) {
    for message in conversationStore.pending(for: contact.id) {
      conversationStore.setTransport(
        outboundChannel(for: contact), messageID: message.id, contactID: contact.id)
    }
    conversationStore.record(
      ChatMessage(mine: false, text: Self.movedToRelaysNotice, system: true),
      for: contact.id, ephemeral: ephemeralContactIDs.contains(contact.id))
  }
}
