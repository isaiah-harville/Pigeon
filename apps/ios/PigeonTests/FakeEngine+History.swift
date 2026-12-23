import Foundation
import PigeonClientSDK

/// The app keeps its own history and never asks the engine for one.
nonisolated extension FakeEngine {
  private var historyIsOff: MessagingError { refused("this client keeps no history") }

  func clearHistory(conversation _: HistoryConversation) throws { throw historyIsOff }
  func deleteAllHistory() throws { throw historyIsOff }
  func deleteHistoryMessage(message _: HistoryMessageRef) throws { throw historyIsOff }
  func fetchHistoryAttachment(message _: HistoryMessageRef, index _: UInt32, path _: String)
    async throws
  { throw historyIsOff }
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
  func keepHistoryAttachment(message _: HistoryMessageRef, index _: UInt32, path _: String)
    async throws
  { throw historyIsOff }
  func restartHistoryStore() async throws { throw historyIsOff }
  func rotateHistoryKey() async throws { throw historyIsOff }
  func searchHistory(
    query _: String, conversation _: HistoryConversation?, before _: Data?, limit _: UInt32
  ) throws -> HistorySearchPage { throw historyIsOff }
  func syncHistory() async throws -> HistorySync { throw historyIsOff }
  func useHistory(option _: HistoryOption) throws { throw historyIsOff }
  func useSharedHistory(keys _: HistoryKeyStore, store _: HistoryStoreHandler) throws {
    throw historyIsOff
  }
}
