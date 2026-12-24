import Foundation
import PigeonClientSDK

/// The app never syncs its history, nor sends it to another device.
nonisolated extension FakeEngine {
  private var historyIsOff: MessagingError { refused("this client keeps no history") }

  func useHistory(option _: HistoryOption) throws { lock.withLock { keepsHistory = true } }

  private func history<Value>(_ body: (inout FakeHistory) throws -> Value) throws -> Value {
    try lock.withLock {
      if isClosed { throw MessagingError.Closed }
      guard keepsHistory else { throw historyIsOff }
      if historyFails { throw MessagingError.Storage(message: "the disk is full") }
      return try body(&state.history)
    }
  }

  func changeHistoryNotes(put: [HistoryNote], deleted: [HistoryNoteRef]) throws {
    try history { $0.change(put: put, deleted: deleted) }
  }
  func historyNotes() throws -> [HistoryNote] { try history { $0.notes } }
  func importHistory(import: HistoryImport) throws { try history { $0.importAll(`import`) } }
  func setEphemeralHistoryChats(chats: [HistoryConversation]) throws {
    try history { $0.ephemeral = Set(chats) }
  }
  func clearHistory(conversation: HistoryConversation) throws {
    try history { $0.clear(conversation) }
  }
  func deleteHistoryMessage(message: HistoryMessageRef) throws {
    try history { $0.delete(message) }
  }
  func historyConversations() throws -> [HistoryConversation] {
    try history { Array(Set($0.messages.map(\.conversation))) }
  }
  func historyMessage(message: HistoryMessageRef) throws -> HistoryMessage? {
    try history { $0.message(message) }
  }
  func historyMessages(conversation: HistoryConversation, before _: Data?, limit _: UInt32) throws
    -> [HistoryMessage]
  {
    try history { history in
      history.messages.filter { $0.conversation == history.name(of: conversation) }
    }
  }

  /// Records what the client files before it hands over its next event.
  func recordArrivals() throws {
    guard keepsHistory else { return }
    let me = state.memberID
    let arrived = state.events.first?.body
    let started = started
    let own = Set(state.linkedDevices.map(\.device))
    try history { history in
      history.ownDevices = own
      if started { history.recordEchoes(me: me) }
      if let arrived { history.record(arrived, me: me, chat: nil) }
    }
  }

  func approveHistory(device: String, code: String) throws {
    try edit { state in
      guard
        let index = state.approvals.firstIndex(where: { $0.device == device && $0.code == code })
      else { throw MessagingError.Refused(message: "that is not the code for this device now") }
      state.approvals.remove(at: index)
      state.transfers.append(
        HistoryTransfer(device: device, direction: .sending, messages: 0, isFinished: false))
    }
  }
  func askForOldMessages(name: String, model _: String) throws {
    try edit { state in
      state.askedAs.append(name)
      state.historyCodes = state.linkedDevices.filter { !$0.isThisDevice }.map {
        HistoryCode(device: $0.device, name: $0.name, code: nil)
      }
    }
  }
  func confirmRecoveryKey(typed _: String) throws { throw historyIsOff }
  func createRecoveryKey() throws -> String { throw historyIsOff }
  func declineHistory(device: String) throws {
    try edit { state in
      for index in state.approvals.indices where state.approvals[index].device == device {
        state.approvals[index].status = .notNow
      }
    }
  }
  func deleteAllHistory() throws { throw historyIsOff }
  func fetchHistoryAttachment(message _: HistoryMessageRef, index _: UInt32, path: String)
    async throws
  {
    historyFetches += 1
    guard let historyFile else { throw historyIsOff }
    try historyFile.write(to: URL(fileURLWithPath: path))
  }
  func findHistoryBackup(key _: String) async throws -> HistoryBackup { throw historyIsOff }
  func historyCodes() throws -> [HistoryCode] { read { $0.historyCodes } }
  func historyContacts() throws -> [HistoryContact] { try history { $0.people } }
  func historyGroupName(groupId _: String) throws -> String? { try history { _ in nil } }
  func historyReadUpToMs(conversation: HistoryConversation) throws -> Int64? {
    try history { $0.readUpTo[$0.name(of: conversation)] }
  }
  func historyTransfers() throws -> [HistoryTransfer] { read { $0.transfers } }
  func keepHistoryAttachment(message _: HistoryMessageRef, index _: UInt32, path _: String)
    async throws
  { throw historyIsOff }
  func pendingApprovals() throws -> [DeviceApproval] { read { $0.approvals } }
  func recoveryStatus() throws -> RecoveryStatus { throw historyIsOff }
  func emptyHistoryStore() async throws { throw historyIsOff }
  func restartHistoryStore() async throws { throw historyIsOff }
  func restoreHistory(key _: String) async throws -> HistoryBackup { throw historyIsOff }
  func rotateHistoryKey() async throws { throw historyIsOff }
  func searchHistory(
    query _: String, conversation _: HistoryConversation?, before _: Data?, limit _: UInt32
  ) throws -> HistorySearchPage { throw historyIsOff }
  func syncHistory() async throws -> HistorySync { throw historyIsOff }
  func turnOffRecovery() throws { throw historyIsOff }
  func useBackedUpHistory(store _: HistoryStoreHandler) throws { throw historyIsOff }
  func useSharedHistory(keys _: HistoryKeyStore, store _: HistoryStoreHandler) throws {
    throw historyIsOff
  }
}
