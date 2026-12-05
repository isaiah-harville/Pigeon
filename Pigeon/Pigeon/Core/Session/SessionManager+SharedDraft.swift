import Foundation

/// Text another app shared, waiting to prefill the composer of the chat the
/// user picked for it. `chatID` is a contact id or a group id.
struct SharedDraft: Equatable {
  let chatID: Data
  let text: String
}

extension SessionManager {
  /// The draft for this chat, cleared so it prefills the composer once.
  func takeSharedDraft(for chatID: Data) -> String? {
    guard let pending = pendingSharedDraft, pending.chatID == chatID else { return nil }
    pendingSharedDraft = nil
    return pending.text
  }
}
