import SwiftUI

/// Chats from the user's other devices whose people and groups this phone does
/// not have.
struct RestoredChatsSection: View {
  @Environment(SessionManager.self) private var session
  @State private var pendingDeletion: ConversationID?

  var body: some View {
    let chats = session.restoredChats
    if !chats.isEmpty {
      Section("Old Chats") {
        ForEach(chats) { chat in
          NavigationLink {
            RestoredChatView(conversation: chat.conversation)
          } label: {
            RestoredChatRow(chat: chat)
          }
          .listRowInsets(EdgeInsets(top: 8, leading: 16, bottom: 8, trailing: 16))
          .swipeActions(edge: .trailing) {
            Button("Delete Chat", systemImage: "trash", role: .destructive) {
              pendingDeletion = chat.conversation
            }
          }
        }
      }
      .confirmationDialog(
        "Delete this chat?",
        isPresented: Binding(
          get: { pendingDeletion != nil }, set: { if !$0 { pendingDeletion = nil } }),
        titleVisibility: .visible, presenting: pendingDeletion
      ) { conversation in
        Button("Delete Chat", role: .destructive) { session.deleteRestoredChat(conversation) }
        Button("Cancel", role: .cancel) {}
      } message: { _ in
        Text("Messages are removed from \(session.deletionReach).")
      }
    }
  }
}

private struct RestoredChatRow: View {
  let chat: RestoredChat

  var body: some View {
    HStack(spacing: 14) {
      RestoredAvatar(chat: chat, size: 52)
      VStack(alignment: .leading, spacing: 3) {
        HStack {
          Text(chat.name).font(.headline).lineLimit(1)
          Spacer()
          Text(chat.date, format: .dateTime.day().month().year())
            .font(.caption).foregroundStyle(.secondary)
        }
        Text(chat.lastLine).font(.subheadline).foregroundStyle(.secondary).lineLimit(1)
      }
    }
    .padding(.vertical, 2)
  }
}

private struct RestoredAvatar: View {
  let chat: RestoredChat
  let size: CGFloat

  var body: some View {
    switch chat.conversation {
    case .direct(let id): Avatar(mark: .initials(chat.name), seed: id, size: size)
    case .group(let id): Avatar(mark: .group, seed: id, size: size)
    }
  }
}

/// A chat to read. Adding the contact turns it into one to write in.
struct RestoredChatView: View {
  @Environment(SessionManager.self) private var session
  @Environment(\.dismiss) private var dismiss
  let conversation: ConversationID

  @State private var media = ChatMediaPresentation()
  @State private var couldNotAdd = false

  var body: some View {
    let lines = session.restoredLines(in: conversation)
    ScrollView {
      LazyVStack(spacing: 8) {
        ForEach(lines) { line in
          RestoredLineView(line: line) { media.open($0, at: line.location) }
        }
      }
      .padding()
    }
    .defaultScrollAnchor(.bottom)
    .safeAreaInset(edge: .bottom) { footer }
    .navigationTitle(session.conversationName(conversation))
    .navigationBarTitleDisplayMode(.inline)
    .chatMedia($media, photos: photos, senderName: session.senderName) { _ in }
    .alert("Contact Not Added", isPresented: $couldNotAdd) {
      Button("OK", role: .cancel) {}
    } message: {
      Text("Their old contact card no longer works. Ask them for a new one.")
    }
  }

  @ViewBuilder
  private var footer: some View {
    let chat = session.restoredChat(conversation)
    VStack(spacing: 10) {
      Text(note(chat))
        .font(.footnote)
        .foregroundStyle(.secondary)
        .multilineTextAlignment(.center)
      if let chat, chat.card != nil, !chat.hasRequest {
        Button {
          if session.addContact(from: chat) { dismiss() } else { couldNotAdd = true }
        } label: {
          Text("Add contact").frame(maxWidth: .infinity)
        }
        .buttonStyle(.borderedProminent)
      }
    }
    .frame(maxWidth: .infinity)
    .padding()
    .background(.bar)
  }

  private func note(_ chat: RestoredChat?) -> String {
    switch conversation {
    case .group: "You can read this group. To write in it, ask someone there to add you again."
    case .direct where chat?.hasRequest == true:
      "You can read this chat. They sent you a message request. Accept it to write to them."
    case .direct where chat?.card != nil:
      "You can read this chat. To write, add them as a contact. They get a message request."
    case .direct: "You can read this chat. To write, scan their code or open their link."
    }
  }

  private var photos: [ChatPhoto] {
    switch conversation {
    case .direct(let id):
      ChatPhotos.direct(session.conversationStore.messages(for: id), contactID: id)
    case .group(let id): session.groupPhotos(in: id)
    }
  }
}

private struct RestoredLineView: View {
  let line: RestoredLine
  let onOpen: (MessageAttachment) -> Void

  var body: some View {
    if line.isDeleted {
      DeletedForEveryoneBubble(mine: line.mine)
    } else {
      VStack(alignment: line.mine ? .trailing : .leading, spacing: 3) {
        if let sender = line.sender {
          Text(sender).font(.caption.weight(.semibold)).foregroundStyle(.secondary)
        }
        HStack {
          if line.mine { Spacer(minLength: 48) }
          content
          if !line.mine { Spacer(minLength: 48) }
        }
        if !line.reactions.isEmpty {
          HStack(spacing: 4) {
            ForEach(Array(line.reactions.enumerated()), id: \.offset) { _, reaction in
              ReactionChip(reaction: reaction, personal: false)
            }
          }
        }
        Text(caption).font(.caption2).foregroundStyle(.secondary)
      }
      .frame(maxWidth: .infinity, alignment: line.mine ? .trailing : .leading)
    }
  }

  private var caption: String {
    let date = line.date.formatted(date: .abbreviated, time: .shortened)
    return line.isEdited ? date + " · Edited" : date
  }

  private var content: some View {
    VStack(alignment: line.mine ? .trailing : .leading, spacing: 4) {
      if !line.attachments.isEmpty {
        MessageAttachmentsView(
          attachments: line.attachments, location: line.location, mine: line.mine,
          onOpen: onOpen
        ) {}
      }
      if line.attachments.isEmpty || !line.text.isEmpty || line.quote != nil { bubble }
    }
  }

  private var bubble: some View {
    VStack(alignment: .leading, spacing: 4) {
      if let quote = line.quote { ReplyBubblePreview(text: quote, mine: line.mine) }
      LinkedMessageBody(text: line.text, mine: line.mine, linkPreview: line.linkPreview)
    }
    .messageBubble(mine: line.mine)
    .contextMenu {
      MessageCopyButton(text: line.text)
      MessageLinkMenu(text: line.text)
    }
  }
}
