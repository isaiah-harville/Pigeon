import Foundation
import PigeonClientSDK

extension SessionManager {

  func toggleReaction(_ emoji: String, for message: ChatMessage, in contact: Contact) {
    guard let current = conversationStore.message(id: message.id, for: contact.id) else { return }
    let reaction = current.personalReaction == emoji ? nil : emoji
    if sendReaction(reaction, to: current, in: contact), current.kept?.differs == false {
      adopt(messageID: message.id, contactID: contact.id)
    } else {
      conversationStore.changeUnheld(messageID: message.id, contactID: contact.id) { message in
        if !message.deletedForEveryone { message.personalReaction = reaction }
      }
    }
    persist()
  }

  func recordReaction(_ emoji: String?, to wireID: String, from contact: Contact, device: Data)
    throws
  {
    guard let id = messageID(wireID, in: contact, from: device) else { return }
    try change(messageID: id, wireID: wireID, contactID: contact.id) { message in
      guard !message.deletedForEveryone else { return }
      message.otherReactions = emoji.map { [ChatMessage.clampReaction($0)] } ?? []
    }
    guard persist() else { throw HistoryError.saveFailed }
  }

  private func sendReaction(_ emoji: String?, to message: ChatMessage, in contact: Contact) -> Bool
  {
    guard let current = knownContact(contact.id),
      current.requestState == .none
    else { return false }
    return command { engine in
      _ = try engine.sendReaction(
        memberId: current.id.hexEncoded, messageId: message.wireID, reaction: emoji)
    }
  }
}
