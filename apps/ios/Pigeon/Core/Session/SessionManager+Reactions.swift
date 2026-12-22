import Foundation
import PigeonClientSDK

extension SessionManager {

  func toggleReaction(_ emoji: String, for message: ChatMessage, in contact: Contact) {
    let current = conversationStore.personalReaction(messageID: message.id, for: contact.id)
    let reaction = current == emoji ? nil : emoji
    setReaction(reaction, messageID: message.id, contactID: contact.id, fromMe: true)
    sendReaction(reaction, messageID: message.id, to: contact)
  }

  func applyReaction(_ emoji: String?, messageID: UUID, from contact: Contact) {
    setReaction(emoji, messageID: messageID, contactID: contact.id, fromMe: false)
  }

  private func sendReaction(_ emoji: String?, messageID: UUID, to contact: Contact) {
    guard let current = contacts.first(where: { $0.id == contact.id }),
      current.requestState == .none
    else { return }
    command { engine in
      _ = try engine.sendReaction(
        memberId: current.id.hexEncoded, messageId: messageID.uuidString, reaction: emoji)
    }
  }

  private func setReaction(
    _ emoji: String?, messageID: UUID, contactID: Data, fromMe: Bool
  ) {
    conversationStore.setReaction(
      emoji, personal: fromMe, messageID: messageID, contactID: contactID)
    persist()
  }

}
