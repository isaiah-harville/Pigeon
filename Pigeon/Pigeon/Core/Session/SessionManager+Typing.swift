import Foundation
import PigeonFFI

/// Typing indicators: always on, never stored, never a notification. They go
/// only to an accepted contact or a group with no blocked member, and only
/// while the chat is on screen.
extension SessionManager {
  func typers(in conversation: ConversationID) -> [Data] {
    typingIndicators[conversation]?.typers(at: Date()) ?? []
  }

  func receiveTyping(_ typing: Bool, from sender: Data, in conversation: ConversationID) {
    guard acceptsTyping(from: sender, in: conversation) else { return }
    typingIndicators[conversation, default: TypingIndicators()].apply(
      typing, from: sender, at: Date())
    scheduleTypingExpiry(conversation)
  }

  func clearTyping(from sender: Data, in conversation: ConversationID) {
    guard typingIndicators[conversation] != nil else { return }
    typingIndicators[conversation]?.clear(sender)
    scheduleTypingExpiry(conversation)
  }

  /// Called as the draft of an on-screen chat changes.
  func draftChanged(_ draft: String, in conversation: ConversationID) {
    guard !draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
      stopTyping(in: conversation)
      return
    }
    guard presenter.isReading(conversation), canSendTyping(in: conversation) else { return }
    var signal = typingSignals[conversation] ?? TypingSignal()
    let announce = signal.keystroke(at: Date())
    typingSignals[conversation] = signal
    if announce { sendTyping(true, in: conversation) }
    scheduleTypingIdleCheck(conversation)
  }

  /// Called on send, on leaving the chat, and after a pause in typing.
  func stopTyping(in conversation: ConversationID) {
    typingIdleChecks[conversation]?.cancel()
    typingIdleChecks[conversation] = nil
    guard var signal = typingSignals[conversation] else { return }
    typingSignals[conversation] = nil
    if signal.stop(), canSendTyping(in: conversation) { sendTyping(false, in: conversation) }
  }

  func canSendTyping(in conversation: ConversationID) -> Bool {
    guard isUnlocked, !isIdentityMoveFrozen else { return false }
    switch conversation {
    case .direct(let id):
      guard let contact = contacts.first(where: { $0.id == id }) else { return false }
      return contact.requestState == .none && !isBlocked(memberID: id)
        && canUseCorePairwise(with: contact)
    case .group(let id):
      guard let group = groups.first(where: { $0.groupID == id }),
        !group.dissolved, group.memberIdentities.contains(myID)
      else { return false }
      return !group.memberIdentities.contains { identity in
        identity != myID && memberID(forRoot: identity).map(isBlocked(memberID:)) == true
      }
    }
  }

  private func acceptsTyping(from sender: Data, in conversation: ConversationID) -> Bool {
    switch conversation {
    case .direct(let id):
      guard sender == id, let contact = contacts.first(where: { $0.id == id }) else { return false }
      return contact.requestState == .none && !isBlocked(memberID: id)
    case .group(let id):
      guard sender != myID, groups.contains(where: { $0.groupID == id }) else { return false }
      return memberID(forRoot: sender).map(isBlocked(memberID:)) != true
    }
  }

  private func sendTyping(_ typing: Bool, in conversation: ConversationID) {
    switch conversation {
    case .direct(let id):
      guard let contact = contacts.first(where: { $0.id == id }) else { return }
      _ = try? sendDirectCoreApplication(.typing(isTyping: typing), id: UUID(), to: contact)
    case .group(let id):
      _ = try? executeCore(
        PigeonCoreCommand(
          id: "send-group-typing:\(UUID().uuidString.lowercased())",
          body: .sendGroupTyping(groupID: id, typing: typing)))
    }
  }

  private func scheduleTypingIdleCheck(_ conversation: ConversationID) {
    typingIdleChecks[conversation]?.cancel()
    typingIdleChecks[conversation] = Task { [weak self] in
      try? await Task.sleep(for: .seconds(TypingSignal.idleTimeout))
      guard let self, !Task.isCancelled else { return }
      self.typingIdleChecks[conversation] = nil
      guard var signal = self.typingSignals[conversation] else { return }
      let stopped = signal.stopIfIdle(at: Date())
      self.typingSignals[conversation] = stopped ? nil : signal
      if stopped, self.canSendTyping(in: conversation) { self.sendTyping(false, in: conversation) }
    }
  }

  private func scheduleTypingExpiry(_ conversation: ConversationID) {
    typingIndicatorExpiries[conversation]?.cancel()
    typingIndicatorExpiries[conversation] = nil
    typingIndicators[conversation]?.prune(at: Date())
    guard let nextExpiry = typingIndicators[conversation]?.nextExpiry else {
      typingIndicators[conversation] = nil
      return
    }
    typingIndicatorExpiries[conversation] = Task { [weak self] in
      try? await Task.sleep(for: .seconds(max(0, nextExpiry.timeIntervalSinceNow)))
      guard let self, !Task.isCancelled else { return }
      self.scheduleTypingExpiry(conversation)
    }
  }
}
