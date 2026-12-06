import PigeonFFI
import SwiftUI

struct ChatsListView: View {
  @Environment(SessionManager.self) private var session
  @Environment(IdentityManager.self) private var identity
  @Environment(\.scenePhase) private var scenePhase

  @State private var showMenu = false
  @State private var showContacts = false
  @State private var showCreateGroup = false
  @State private var showJoinGroup = false
  @State private var openedChatID: Data?
  @State private var pendingChatID: Data?
  @State private var sharedLink: SharedLink?
  @State private var showSharedLink = false
  @State private var pendingDeletion: ConversationID?
  @State private var searchText = ""

  var body: some View {
    NavigationStack {
      content
    }
  }

  private var content: some View {
    Group {
      if !searchText.isEmpty {
        SearchResultsView(query: searchText)
      } else if session.chatContacts.isEmpty && session.incomingMessageRequests.isEmpty
        && activeGroups.isEmpty
      {
        emptyState
      } else {
        contactList
      }
    }
    .overlay(alignment: .bottomTrailing) {
      newConversationMenu
    }
    .navigationTitle("Pigeon")
    .navigationBarTitleDisplayMode(.inline)
    .searchable(text: $searchText, prompt: "Search chats and messages")
    .refreshable { await session.refreshChats() }
    .toolbar { toolbarContent }
    .navigationDestination(item: $openedChatID) { id in
      if let contact = session.contacts.first(where: { $0.id == id }) {
        ChatView(contact: contact)
      } else if session.groups.contains(where: { $0.groupID == id }) {
        GroupChatView(groupID: id)
      }
    }
    .sheet(isPresented: $showMenu) { MenuView() }
    .sheet(isPresented: $showCreateGroup) { CreateGroupView() }
    .sheet(isPresented: $showJoinGroup) {
      JoinGroupView { link in
        (try? session.requestGroupInviteJoin(link)) != nil
      }
    }
    .sheet(isPresented: $showContacts, onDismiss: openPendingChat) {
      ContactsListView { contactID in
        pendingChatID = contactID
        showContacts = false
      }
    }
    .sheet(isPresented: $showSharedLink, onDismiss: finishSharedLink) {
      if let sharedLink {
        SendSharedLinkView(link: sharedLink) { chatID in
          session.pendingSharedDraft = SharedDraft(chatID: chatID, text: sharedLink.draftText)
          pendingChatID = chatID
          showSharedLink = false
        }
      }
    }
    .onAppear(perform: takeSharedLink)
    .onChange(of: scenePhase) { _, phase in
      if phase == .active { takeSharedLink() }
    }
  }

  /// Waits while another sheet is up, so the share stays in the inbox for the
  /// next activation instead of being taken and lost.
  private func takeSharedLink() {
    guard !showSharedLink, !showMenu, !showContacts, !showCreateGroup, !showJoinGroup,
      let link = SharedLinkInbox.shared?.take()
    else { return }
    sharedLink = link
    showSharedLink = true
  }

  private func finishSharedLink() {
    sharedLink = nil
    openPendingChat()
  }

  /// Runs after the contacts sheet fully dismisses so the push lands in the home
  /// stack, not inside the sheet.
  private func openPendingChat() {
    guard let id = pendingChatID else { return }
    pendingChatID = nil
    openedChatID = id
  }

  @ToolbarContentBuilder
  private var toolbarContent: some ToolbarContent {
    ToolbarItem(placement: .topBarLeading) {
      Button {
        showMenu = true
      } label: {
        Image(systemName: "line.3.horizontal")
          .font(.title3.weight(.semibold))
      }
      .accessibilityLabel("Menu")
    }
    ToolbarItem(placement: .principal) {
      Text("Pigeon")
        .font(.system(size: 28, weight: .heavy, design: .rounded).smallCaps())
        .tracking(2)
        .foregroundStyle(.primary)
    }
    ToolbarItem(placement: .topBarTrailing) {
      Button {
        showContacts = true
      } label: {
        Image(systemName: "person.2")
          .font(.title3)
      }
      .accessibilityLabel("Contacts")
    }
  }

  private var newConversationMenu: some View {
    Menu {
      Button {
        showContacts = true
      } label: {
        Label("New Chat", systemImage: "bubble.left")
      }
      Button {
        showCreateGroup = true
      } label: {
        Label("New Group", systemImage: "person.3.fill")
      }
      Button {
        showJoinGroup = true
      } label: {
        Label("Join Group", systemImage: "person.badge.plus")
      }
    } label: {
      Image(systemName: "plus")
        .font(.title2.weight(.semibold))
        .foregroundStyle(.white)
        .frame(width: 56, height: 56)
        .background(Circle().fill(Color.accentColor))
        .shadow(color: .black.opacity(0.2), radius: 6, y: 3)
    }
    .padding(.trailing, 20)
    .padding(.bottom, 20)
    .accessibilityLabel("New conversation")
  }
}

extension ChatsListView {

  private var contactList: some View {
    List {
      messageRequestsSection
      PendingGroupInvitesSection()
      groupRows
      chatRows
      ArchivedChatsRow()
    }
    .listStyle(.plain)
    .contentMargins(.bottom, 88, for: .scrollContent)
    .modifier(ChatDeletionConfirmation(pending: $pendingDeletion))
  }

  private var activeGroups: [PigeonGroupState] {
    session.groups.filter { !$0.dissolved }
  }

  @ViewBuilder
  private var groupRows: some View {
    if !session.listedGroups.isEmpty {
      Section("Groups") {
        ForEach(session.listedGroups, id: \.groupID) { group in
          NavigationLink {
            GroupChatView(groupID: group.groupID)
          } label: {
            GroupRow(group: group)
          }
          .listRowInsets(EdgeInsets(top: 8, leading: 16, bottom: 8, trailing: 16))
          .chatRowActions(.group(group.groupID), deleteTitle: "Clear History") {
            pendingDeletion = .group(group.groupID)
          }
        }
      }
    }
  }

  @ViewBuilder
  private var messageRequestsSection: some View {
    if !session.incomingMessageRequests.isEmpty {
      Section("Message Requests") {
        NavigationLink {
          MessageRequestsView()
        } label: {
          Label(
            "Message Requests (\(session.incomingMessageRequests.count))",
            systemImage: "person.crop.circle.badge.questionmark")
        }
      }
    }
  }

  /// A plain list renders unsectioned rows as part of the section above them.
  @ViewBuilder
  private var chatRows: some View {
    if session.listedGroups.isEmpty || session.listedChatContacts.isEmpty {
      directChatRows
    } else {
      Section("Chats") { directChatRows }
    }
  }

  private var directChatRows: some View {
    ForEach(session.listedChatContacts) { contact in
      NavigationLink {
        ChatView(contact: contact)
      } label: {
        ContactRow(contact: contact)
      }
      .listRowInsets(EdgeInsets(top: 8, leading: 16, bottom: 8, trailing: 16))
      .chatRowActions(.direct(contact.id), deleteTitle: "Delete Chat") {
        pendingDeletion = .direct(contact.id)
      }
    }
  }

  private var hasContacts: Bool {
    session.contacts.contains { $0.requestState != .incoming }
  }

  private var emptyState: some View {
    VStack(spacing: 20) {
      Image(systemName: hasContacts ? "person.2" : "qrcode.viewfinder")
        .font(.system(size: 64, weight: .light))
        .foregroundStyle(.tint)
      VStack(spacing: 6) {
        Text("No conversations yet")
          .font(.title3.weight(.semibold))
        Text(
          hasContacts
            ? "Tap + to start a chat with a contact."
            : "Open Contacts to add someone, then tap + to start a chat."
        )
        .font(.callout)
        .foregroundStyle(.secondary)
        .multilineTextAlignment(.center)
      }
    }
    .padding(40)
    .frame(maxWidth: .infinity, maxHeight: .infinity)
  }

}

struct GroupRow: View {
  @Environment(SessionManager.self) private var session
  let group: PigeonGroupState

  private var latest: GroupChatEntry? {
    session.groupConversations[group.groupID]?.visibleMessages.last
  }

  var body: some View {
    HStack(spacing: 14) {
      Avatar(mark: .group, seed: group.groupID, size: 52)
      VStack(alignment: .leading, spacing: 3) {
        HStack {
          Text(group.name).font(.headline).lineLimit(1)
          Spacer()
          if let date = latest?.date {
            Text(date, style: Calendar.current.isDateInToday(date) ? .time : .date)
              .font(.caption).foregroundStyle(.secondary)
          }
        }
        HStack(spacing: 5) {
          Image(systemName: "lock.shield.fill").font(.caption2).foregroundStyle(.green)
          Text(preview).font(.subheadline).foregroundStyle(.secondary).lineLimit(1)
          Spacer(minLength: 4)
          ChatRowBadges(conversation: .group(group.groupID))
        }
        if session.groupRelayCapacityLimited.contains(group.groupID) {
          Text("Relay full · retrying")
            .font(.caption).foregroundStyle(.orange)
        } else if session.pendingGroupRegistrationIDs.contains(group.groupID) {
          Text("Registering with relay")
            .font(.caption).foregroundStyle(.secondary)
        }
      }
    }
    .padding(.vertical, 2)
  }

  private var preview: String {
    guard let latest else { return "MLS encrypted · \(group.memberIdentities.count) members" }
    switch latest.content {
    case .message(let text, _):
      return (latest.mine ? "You: " : "") + session.groupMessageText(latest, text: text)
    case .deleted: return "You deleted this message"
    case .deletedForEveryone: return ChatMessage.deletedForEveryoneText
    case .status: return "Group membership updated"
    case .securityWarning: return "Security warning"
    }
  }
}

struct ContactRow: View {
  @Environment(SessionManager.self) private var session
  let contact: Contact

  private var secure: Bool { session.canUseCorePairwise(with: contact) }

  var body: some View {
    HStack(spacing: 14) { rowContent }
      .padding(.vertical, 2)
  }

  @ViewBuilder
  private var rowContent: some View {
    Avatar(mark: .initials(contact.displayName), seed: contact.id, size: 52)

    VStack(alignment: .leading, spacing: 3) {
      titleRow
      previewRow
    }
  }

  private var titleRow: some View {
    HStack(spacing: 5) {
      Text(contact.displayName)
        .font(.headline)
        .lineLimit(1)
      VerifiedBadge(verified: session.isVerifiedInPerson(contact))
      if session.isEphemeral(contact) {
        Image(systemName: "clock.arrow.circlepath")
          .font(.caption2)
          .foregroundStyle(.orange)
      }
      Spacer(minLength: 4)
      if let time = timeString {
        Text(time)
          .font(.caption)
          .foregroundStyle(.secondary)
      }
    }
  }

  private var previewRow: some View {
    HStack(spacing: 5) {
      Image(systemName: secure ? "lock.fill" : "lock.open")
        .font(.caption2)
        .foregroundStyle(secure ? .green : .secondary)
      Text(previewText)
        .font(.subheadline)
        .foregroundStyle(.secondary)
        .lineLimit(1)
      Spacer(minLength: 4)
      ChatRowBadges(conversation: .direct(contact.id))
    }
  }

  private var previewText: String {
    guard let message = session.lastMessage(with: contact) else {
      return secure ? "Secure — say hello" : "Connecting…"
    }
    if message.deletedForEveryone { return ChatMessage.deletedForEveryoneText }
    return (message.mine ? "You: " : "") + message.text
  }

  private var timeString: String? {
    guard let date = session.lastMessage(with: contact)?.date else { return nil }
    return Calendar.current.isDateInToday(date)
      ? date.formatted(date: .omitted, time: .shortened)
      : date.formatted(date: .numeric, time: .omitted)
  }
}
