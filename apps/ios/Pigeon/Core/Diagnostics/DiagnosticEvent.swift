import Foundation

/// Closed, identifier-free events allowed in the in-app diagnostic buffer.
/// Cases intentionally carry no associated values: display names, peer ids,
/// relay hosts, payload sizes, and underlying error strings cannot enter logs.
enum DiagnosticEvent: CaseIterable {
  case coreUnavailable
  case refreshingChats
  case lockedDeliveryMigrationFailed
  case manualRetry
  case persistenceFailed
  case ownIdentityScanned
  case contactAdded
  case messageQueued
  case legacyContactsDropped
  case relayChangeFailed
  case spoolUnreadable
  case messageFromUnknownSender
  case leftoversNotDeleted

  var message: String {
    switch self {
    case .coreUnavailable: "Message core not loaded; message kept until it is"
    case .refreshingChats: "Refreshing chats"
    case .lockedDeliveryMigrationFailed:
      "Receive-while-locked upgrade failed; retrying at next unlock"
    case .manualRetry: "Manual delivery retry"
    case .persistenceFailed: "Encrypted-store save failed"
    case .ownIdentityScanned: "Own identity code rejected"
    case .contactAdded: "Contact added"
    case .messageQueued: "Message queued until connected"
    case .legacyContactsDropped: "Contacts from an older Pigeon must share their card again"
    case .relayChangeFailed: "Relay connections could not be changed"
    case .spoolUnreadable: "Mail received while locked could not be read yet"
    case .messageFromUnknownSender: "A message whose sender has no chat was left out"
    case .leftoversNotDeleted: "Files from an earlier version could not be deleted yet"
    }
  }

  var isReleaseVisible: Bool {
    switch self {
    case .coreUnavailable, .lockedDeliveryMigrationFailed, .persistenceFailed,
      .legacyContactsDropped, .relayChangeFailed, .spoolUnreadable,
      .messageFromUnknownSender, .leftoversNotDeleted:
      true
    default:
      false
    }
  }
}

enum DiagnosticLog {
  static func record(_ event: DiagnosticEvent, in lines: inout [String], limit: Int) {
    #if DEBUG
      lines.append(event.message)
    #else
      guard event.isReleaseVisible else { return }
      lines.append(event.message)
    #endif
    if lines.count > limit { lines.removeFirst(lines.count - limit) }
  }
}
