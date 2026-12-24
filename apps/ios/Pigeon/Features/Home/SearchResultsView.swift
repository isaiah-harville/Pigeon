import SwiftUI

/// Results for the chat list's search field: matching chat names, then
/// matching messages, newest first.
struct SearchResultsView: View {
  @Environment(SessionManager.self) private var session
  let query: String

  var body: some View {
    let results = session.searchChats(query)
    if results.chats.isEmpty && results.hits.isEmpty {
      ContentUnavailableView.search(text: query)
    } else {
      List {
        if !results.chats.isEmpty {
          Section("Chats") {
            ForEach(results.chats, id: \.storageKey) { conversation in
              NavigationLink {
                destination(conversation)
              } label: {
                Label(session.conversationName(conversation), systemImage: icon(conversation))
              }
            }
          }
        }
        if !results.hits.isEmpty {
          Section("Messages") {
            ForEach(results.hits) { hit in
              NavigationLink {
                destination(hit.conversation)
              } label: {
                SearchHitRow(
                  hit: hit, query: query.trimmingCharacters(in: .whitespacesAndNewlines),
                  name: session.conversationName(hit.conversation))
              }
            }
          }
        }
      }
      .listStyle(.plain)
    }
  }

  @ViewBuilder
  private func destination(_ conversation: ConversationID) -> some View {
    switch conversation {
    case .direct(let id):
      if let contact = session.contacts.first(where: { $0.id == id }) {
        ChatView(contact: contact)
      } else {
        RestoredChatView(conversation: conversation)
      }
    case .group(let id):
      if session.groups.contains(where: { $0.groupID == id }) {
        GroupChatView(groupID: id)
      } else {
        RestoredChatView(conversation: conversation)
      }
    }
  }

  private func icon(_ conversation: ConversationID) -> String {
    if case .group = conversation { return "person.3" }
    return "person"
  }
}

private struct SearchHitRow: View {
  let hit: MessageSearch.Hit
  let query: String
  let name: String

  var body: some View {
    VStack(alignment: .leading, spacing: 3) {
      HStack {
        Text(name).font(.headline).lineLimit(1)
        Spacer()
        Text(hit.date, format: .dateTime.month(.abbreviated).day())
          .font(.caption)
          .foregroundStyle(.secondary)
      }
      Text(highlighted)
        .font(.subheadline)
        .foregroundStyle(.secondary)
        .lineLimit(2)
    }
    .accessibilityElement(children: .combine)
  }

  private var highlighted: AttributedString {
    var text = AttributedString((hit.mine ? "You: " : "") + hit.snippet)
    if let range = text.range(of: query, options: [.caseInsensitive, .diacriticInsensitive]) {
      text[range].foregroundColor = .primary
      text[range].font = .subheadline.weight(.semibold)
    }
    return text
  }
}
