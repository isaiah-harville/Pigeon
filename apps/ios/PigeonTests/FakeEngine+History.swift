import Foundation
import PigeonClientSDK

/// The app keeps its own history and never asks the engine for one.
nonisolated extension FakeEngine {
  private var historyIsOff: MessagingError { refused("this client keeps no history") }

  func approveHistory(device _: String, code _: String) throws { throw historyIsOff }
  func askForOldMessages(name _: String, model _: String) throws { throw historyIsOff }
  func changeHistoryNotes(put _: [HistoryNote], deleted _: [HistoryNoteRef]) throws {
    throw historyIsOff
  }
  func historyNotes() throws -> [HistoryNote] { throw historyIsOff }
  func importHistory(import _: HistoryImport) throws { throw historyIsOff }
  func setEphemeralHistoryChats(chats _: [HistoryConversation]) throws { throw historyIsOff }
  func clearHistory(conversation _: HistoryConversation) throws { throw historyIsOff }
  func confirmRecoveryKey(typed _: String) throws { throw historyIsOff }
  func createRecoveryKey() throws -> String { throw historyIsOff }
  func declineHistory(device _: String) throws { throw historyIsOff }
  func deleteAllHistory() throws { throw historyIsOff }
  func deleteHistoryMessage(message _: HistoryMessageRef) throws { throw historyIsOff }
  func fetchHistoryAttachment(message _: HistoryMessageRef, index _: UInt32, path _: String)
    async throws
  { throw historyIsOff }
  func findHistoryBackup(key _: String) async throws -> HistoryBackup { throw historyIsOff }
  func historyCodes() throws -> [HistoryCode] { throw historyIsOff }
  func historyContacts() throws -> [HistoryContact] { throw historyIsOff }
  func historyConversations() throws -> [HistoryConversation] { throw historyIsOff }
  func historyGroupName(groupId _: String) throws -> String? { throw historyIsOff }
  func historyMessage(message _: HistoryMessageRef) throws -> HistoryMessage? { throw historyIsOff }
  func historyMessages(conversation _: HistoryConversation, before _: Data?, limit _: UInt32) throws
    -> [HistoryMessage]
  { throw historyIsOff }
  func historyReadUpToMs(conversation _: HistoryConversation) throws -> Int64? {
    throw historyIsOff
  }
  func historyTransfers() throws -> [HistoryTransfer] { throw historyIsOff }
  func keepHistoryAttachment(message _: HistoryMessageRef, index _: UInt32, path _: String)
    async throws
  { throw historyIsOff }
  func pendingApprovals() throws -> [DeviceApproval] { throw historyIsOff }
  func recoveryStatus() throws -> RecoveryStatus { throw historyIsOff }
  func restartHistoryStore() async throws { throw historyIsOff }
  func restoreHistory(key _: String) async throws -> HistoryBackup { throw historyIsOff }
  func rotateHistoryKey() async throws { throw historyIsOff }
  func searchHistory(
    query _: String, conversation _: HistoryConversation?, before _: Data?, limit _: UInt32
  ) throws -> HistorySearchPage { throw historyIsOff }
  func syncHistory() async throws -> HistorySync { throw historyIsOff }
  func turnOffRecovery() throws { throw historyIsOff }
  func useBackedUpHistory(store _: HistoryStoreHandler) throws { throw historyIsOff }
  func useHistory(option _: HistoryOption) throws { throw historyIsOff }
  func useSharedHistory(keys _: HistoryKeyStore, store _: HistoryStoreHandler) throws {
    throw historyIsOff
  }
}
