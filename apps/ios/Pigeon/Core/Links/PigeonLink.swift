import Foundation

/// Pigeon's own links: a contact card or a group invite. They open in the app
/// and show a native card; nothing ever fetches them for a preview.
enum PigeonLink: Equatable {
  case contact(ContactCard)
  case groupInvite(GroupInviteLink)

  init?(_ url: URL) {
    let code = url.absoluteString
    if let card = ContactCard(scanned: code) {
      self = .contact(card)
    } else if let invite = GroupInviteLink(scanned: code) {
      self = .groupInvite(invite)
    } else {
      return nil
    }
  }

  static func isPigeonLink(_ url: URL) -> Bool {
    switch url.scheme?.lowercased() {
    case "pigeon": return true
    case "https", "http": return url.host()?.lowercased() == "pigeonwire.app"
    default: return false
    }
  }

  static func == (lhs: PigeonLink, rhs: PigeonLink) -> Bool {
    switch (lhs, rhs) {
    case (.contact(let left), .contact(let right)): return left == right
    case (.groupInvite(let left), .groupInvite(let right)): return left.ticket == right.ticket
    default: return false
    }
  }
}

enum LinkPreviewSettings {
  static let key = "pigeon.linkPreviews.enabled"

  static var isEnabled: Bool { isEnabled(in: .standard) }

  static func isEnabled(in defaults: UserDefaults) -> Bool {
    defaults.object(forKey: key) as? Bool ?? true
  }

  static func setEnabled(_ enabled: Bool, in defaults: UserDefaults) {
    defaults.set(enabled, forKey: key)
  }
}
