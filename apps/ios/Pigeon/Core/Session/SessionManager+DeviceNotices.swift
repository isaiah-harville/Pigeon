import Foundation
import PigeonClientSDK

/// Something about a person's devices that their chat shows as a line.
nonisolated enum DeviceNotice {
  case changed(DeviceListChange)
  /// The person's other devices get the messages.
  case deviceMissedMessages
  case messagesMissed(count: UInt64)
}

nonisolated struct DeviceListChange {
  /// By member id, as the other two.
  let added: [Data]
  let removed: [Data]
  let rejected: [Data]
  let allReplaced: Bool
}

extension SessionManager {
  /// `eventID` names the event the notice came in, so that one that comes
  /// again adds nothing.
  func record(_ notice: DeviceNotice, in chat: Data, eventID: String) throws {
    guard let contact = contact(ofPerson: chat) else { return }
    for (index, line) in lines(for: notice, about: contact, in: chat).enumerated() {
      var message = ChatMessage(mine: false, text: line, system: true)
      message.id = ChatMessage.historyID(
        applicationID: "\(eventID):\(index)", sender: chat)
      message.event = .devices
      guard !conversationStore.contains(messageID: message.id, for: contact.id) else { continue }
      guard record(message, for: contact.id) else { throw HistoryError.saveFailed }
    }
  }

  private func lines(for notice: DeviceNotice, about contact: Contact, in chat: Data) -> [String] {
    let name = contact.displayName
    switch notice {
    case .deviceMissedMessages: return ["Some messages did not reach one of \(name)’s devices."]
    case .messagesMissed(let count):
      return [
        count == 1
          ? "A message from \(name) did not reach this device."
          : "\(count) messages from \(name) did not reach this device."
      ]
    case .changed(let change):
      let added = change.added.filter { $0 != contact.firstDevice }
      var lines = added.map { addedLine($0, by: contact, in: chat) }
      if change.allReplaced {
        lines.append("\(name) replaced all their devices.")
      } else if change.removed.count == 1 {
        lines.append("\(name) removed a device.")
      } else if !change.removed.isEmpty {
        lines.append("\(name) removed \(change.removed.count) devices.")
      }
      if !change.rejected.isEmpty {
        lines.append("\(name) says that a device is not theirs. It gets no more messages.")
      }
      return lines
    }
  }

  private func addedLine(_ device: Data, by contact: Contact, in chat: Data) -> String {
    let named = deviceName(of: device, in: chat).map { ", “\($0)”" } ?? ""
    let trust = try? engine?.contacts().first { $0.memberId == device.hexEncoded }?.trust
    let verify =
      trust == .verifiedInPerson ? "" : " Compare its safety number to verify it."
    return "\(contact.displayName) added a device\(named).\(verify)"
  }
}
