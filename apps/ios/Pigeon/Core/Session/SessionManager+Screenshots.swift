import Foundation

extension SessionManager {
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
    transmit(event, to: contact)
  }
}
