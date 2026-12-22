import Foundation
import PigeonFFI

/// Versions up to 2.4 could keep a chat on Bluetooth and local Wi-Fi. Pigeon
/// delivers only over relays, so those chats move to relays on the first
/// unlock after the update.
extension SessionManager {
  static let movedToRelaysNotice = "Pigeon no longer delivers nearby. This chat now uses relays."

  /// Tells each contact to use relays too: an earlier version of their app
  /// keeps sending nearby until it hears so. A chat stays in `localChatIDs`,
  /// and is tried again at the next unlock, until the core has that message.
  /// Messages still waiting for someone nearby go to the contact's relays.
  func moveLocalChatsToRelays() {
    for contactID in localChatIDs {
      if let contact = contacts.first(where: { $0.id == contactID }),
        contact.requestState == .none
      {
        do {
          try sendDirectCoreApplication(.transportState(.relay), id: UUID(), to: contact)
        } catch {
          continue
        }
        for message in conversationStore.pending(for: contactID) {
          setTransport(outboundChannel(for: contact), messageID: message.id, contactID: contactID)
        }
        conversationStore.record(
          ChatMessage(mine: false, text: Self.movedToRelaysNotice, system: true),
          for: contactID, ephemeral: ephemeralContactIDs.contains(contactID))
      }
      localChatIDs.remove(contactID)
    }
  }
}
