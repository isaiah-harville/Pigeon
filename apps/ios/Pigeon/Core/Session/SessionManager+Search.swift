import Foundation
import PigeonClientSDK

extension SessionManager {
  /// Every chat with its readable messages, for `MessageSearch`. System
  /// notices, deleted messages, and cleared group history are left out.
  var searchableChats: [MessageSearch.Chat] {
    let direct = chatContacts.map { contact in
      MessageSearch.Chat(
        id: .direct(contact.id), name: contact.displayName,
        messages: messages(with: contact).filter { !$0.system }.map { message in
          MessageSearch.Message(
            id: message.id.uuidString, text: message.text, date: message.date, mine: message.mine)
        })
    }
    let grouped = groups.filter { !$0.dissolved }.map { group in
      MessageSearch.Chat(
        id: .group(group.groupID), name: group.name,
        messages: (groupConversations[group.groupID]?.messages ?? []).compactMap { entry in
          guard case .message(let text, _) = entry.content, !isFromBlockedMember(entry) else {
            return nil
          }
          return MessageSearch.Message(id: entry.id, text: text, date: entry.date, mine: entry.mine)
        })
    }
    return grouped + direct
      + restoredChats.map { chat in
        MessageSearch.Chat(
          id: chat.conversation, name: chat.name,
          messages: restoredLines(in: chat.conversation).filter { !$0.isDeleted }.map { line in
            MessageSearch.Message(id: line.id, text: line.text, date: line.date, mine: line.mine)
          })
      }
  }

  func searchChats(_ query: String) -> MessageSearch.Results {
    MessageSearch.run(query, in: searchableChats)
  }

  func conversationName(_ conversation: ConversationID) -> String {
    switch conversation {
    case .direct(let id): contacts.first { $0.id == id }?.displayName ?? restoredName(of: id)
    case .group(let id):
      groups.first { $0.groupID == id }?.name ?? restoredNames.groups[id] ?? "Group"
    }
  }
}
