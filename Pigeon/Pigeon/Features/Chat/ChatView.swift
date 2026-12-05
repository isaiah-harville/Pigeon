import PigeonFFI
import SwiftUI

struct ChatView: View {
  @Environment(SessionManager.self) private var session
  let contact: Contact

  @State private var draft = ""
  @State private var showSafetyNumber = false
  @State private var showContactInfo = false
  @State private var confirmBlock = false
  @State private var messageToDelete: ChatMessage?
  @State private var showRename = false
  @State private var newName = ""
  @State private var replyTarget: ChatMessage?
  @State private var editTarget: ChatMessage?
  @State private var messageToDeleteForEveryone: ChatMessage?
  @State private var expandedEdits: Set<UUID> = []
  @State private var isAtBottom = true
  @State private var linkPreview = LinkPreviewDraft.live()
  @State private var attachments = ComposerAttachments()
  @State private var viewerRequest: AttachmentViewerRequest?
  @FocusState private var composerFocused: Bool

  private static let bottomAnchor = "chat-bottom"

  var body: some View {
    chatLayout
      .navigationBarTitleDisplayMode(.inline)
      .onAppear {
        session.openConversation(.direct(contact.id))
        if let shared = session.takeSharedDraft(for: contact.id) { draft = shared }
      }
      .onDisappear { session.closeConversation(.direct(contact.id)) }
      .toolbar { chatToolbar }
      .modifier(
        ChatContactActions(
          contact: contact, showInfo: $showContactInfo, confirmBlock: $confirmBlock)
      )
      .deleteForMeConfirmation(
        isPresented: Binding(
          get: { messageToDelete != nil }, set: { if !$0 { messageToDelete = nil } })
      ) {
        if let messageToDelete { session.deleteForMe(messageToDelete, in: contact) }
      }
      .deleteForEveryoneConfirmation(
        isPresented: Binding(
          get: { messageToDeleteForEveryone != nil },
          set: { if !$0 { messageToDeleteForEveryone = nil } })
      ) {
        if let messageToDeleteForEveryone {
          session.deleteForEveryone(messageToDeleteForEveryone, in: contact)
        }
      }
      .onChange(of: draft) { _, text in
        if editTarget == nil { session.draftChanged(text, in: .direct(contact.id)) }
      }
      .attachmentViewer($viewerRequest)
      .sheet(isPresented: $showSafetyNumber) {
        SafetyNumberSheet(
          number: session.safetyNumber(with: contact), name: contact.displayName,
          isVerified: session.isVerifiedInPerson(contact)
        ) { session.markVerifiedInPerson(contact) }
      }
      .alert("Rename Contact", isPresented: $showRename) {
        TextField("Name", text: $newName)
        Button("Cancel", role: .cancel) {}
        Button("Save") { session.renameContact(contact, to: newName) }
      }
  }

  private var chatLayout: some View {
    VStack(spacing: 0) {
      ChatStatusBanner(contact: contact)
      messagesScroll
      composer
      if session.hasRelay,
        ChatInteraction.canConfigureChat(requestState: contact.requestState)
      {
        TransportPill(contact: contact)
          .padding(.bottom, 6)
      }
    }
    .dropDestination(for: PickedMedia.self) { items, _ in
      guard session.canSendMessage(to: contact) else { return false }
      attachments.add(dropped: items)
      return true
    }
  }

  private var messagesScroll: some View {
    let messages = session.messages(with: contact)
    let lastOutgoingID = messages.last { $0.mine && !$0.system }?.id
    let dayStarts = Self.dayStarts(in: messages)
    return ScrollViewReader { proxy in
      ScrollView {
        LazyVStack(alignment: .leading, spacing: 6) {
          ForEach(messages) { message in
            if dayStarts.contains(message.id) {
              daySeparator(for: message.date)
            }
            bubble(message, lastOutgoingID: lastOutgoingID).id(message.id)
          }
          TimelineTail(
            typing: !typers.isEmpty, typingNames: [], anchor: Self.bottomAnchor,
            isAtBottom: $isAtBottom)
        }
        .padding()
      }
      .scrollDismissesKeyboard(.interactively)
      .onChange(of: messages.count) {
        guard isAtBottom || messages.last?.mine == true else { return }
        withAnimation { proxy.scrollTo(Self.bottomAnchor, anchor: .bottom) }
      }
      .onAppear { proxy.scrollTo(Self.bottomAnchor, anchor: .bottom) }
      .onChange(of: typers.isEmpty) {
        guard isAtBottom else { return }
        withAnimation { proxy.scrollTo(Self.bottomAnchor, anchor: .bottom) }
      }
    }
  }

  private var typers: [Data] { session.typers(in: .direct(contact.id)) }

  private static func dayStarts(in messages: [ChatMessage]) -> Set<UUID> {
    var starts: Set<UUID> = []
    var previous: Date?
    let calendar = Calendar.current
    for message in messages {
      if previous.map({ !calendar.isDate(message.date, inSameDayAs: $0) }) ?? true {
        starts.insert(message.id)
      }
      previous = message.date
    }
    return starts
  }

  private var composer: some View {
    ChatComposer(
      draft: $draft, replyTarget: $replyTarget, focus: $composerFocused,
      linkPreview: linkPreview, attachments: attachments,
      enabled: session.canSendMessage(to: contact),
      disabledMessage: contact.requestState == .outgoing
        ? "You sent an introduction. You can send more after they accept." : nil,
      editingText: editTarget?.text,
      onCancelEdit: cancelEdit
    ) { text, reply, preview in
      if let editTarget {
        session.edit(editTarget, to: text, in: contact)
        self.editTarget = nil
      } else {
        send(text, reply: reply, preview: preview)
      }
    }
  }

  /// A message with attachments goes without a link preview: a preview's
  /// image must name one of the message's own attachments.
  private func send(_ text: String, reply: ChatMessage?, preview: PigeonLinkPreview?) {
    guard !attachments.isEmpty else {
      session.send(
        text, replySnippet: reply?.replySnippetText, linkPreview: preview, to: contact)
      return
    }
    let includeLocation = attachments.includeLocation
    do {
      try session.send(
        text, attachments: attachments.take(), includingLocation: includeLocation,
        replySnippet: reply?.replySnippetText, to: contact)
    } catch {
      attachments.error = error.localizedDescription
    }
  }

  private func beginEdit(_ message: ChatMessage) {
    replyTarget = nil
    editTarget = message
    draft = message.text
    composerFocused = true
  }

  private func cancelEdit() {
    editTarget = nil
    draft = ""
  }

}

extension ChatView {

  @ToolbarContentBuilder
  private var chatToolbar: some ToolbarContent {
    ToolbarItem(placement: .principal) {
      Button {
        showContactInfo = true
      } label: {
        HStack(spacing: 5) {
          Text(contact.displayName)
            .font(.headline)
            .lineLimit(1)
          VerifiedBadge(verified: session.isVerifiedInPerson(contact), font: .caption)
        }
      }
      .buttonStyle(.plain)
      .accessibilityHint("Shows contact info")
    }
    ToolbarItem(placement: .primaryAction) {
      Menu {
        chatMenuContent
      } label: {
        Image(systemName: "ellipsis.circle")
      }
    }
  }

  @ViewBuilder
  private var chatMenuContent: some View {
    if !session.advertisedRelays(for: contact).isEmpty {
      Section("Relay Selection") {
        RelayPicker(contact: contact)
      }
    }
    if contact.requestState == .none, !session.relayURLs.isEmpty {
      Section("Share Relay") {
        ForEach(session.relayURLs, id: \.self) { url in
          Button {
            session.shareRelay(url, with: contact)
          } label: {
            Label(url.host ?? url.absoluteString, systemImage: "square.and.arrow.up")
          }
        }
      }
    }
    if ChatInteraction.canConfigureChat(requestState: contact.requestState) {
      Section("Chat") {
        Toggle(isOn: ephemeralBinding) {
          Label("Ephemeral Chat", systemImage: "clock.arrow.circlepath")
        }
      }
    }
    Section("Notifications") {
      MuteMenu(conversation: .direct(contact.id))
    }
    Section("Contact") {
      Button {
        newName = contact.displayName
        showRename = true
      } label: {
        Label("Rename", systemImage: "pencil")
      }
      Button {
        showSafetyNumber = true
      } label: {
        Label("Safety Number", systemImage: "checkmark.shield")
      }
      ChatContactMenuItems(
        contact: contact, showInfo: $showContactInfo, confirmBlock: $confirmBlock)
    }
  }

  private var ephemeralBinding: Binding<Bool> {
    Binding(
      get: { session.isEphemeral(contact) },
      set: { session.setEphemeral($0, for: contact) }
    )
  }

  @ViewBuilder
  private func bubble(_ message: ChatMessage, lastOutgoingID: UUID?) -> some View {
    if message.deletedForEveryone {
      DeletedForEveryoneBubble(mine: message.mine)
        .contextMenu {
          Button(role: .destructive) {
            messageToDelete = message
          } label: {
            Label("Delete for Me", systemImage: "trash")
          }
        }
    } else if message.system && message.event != .relayRecommendation {
      ChatTimelineMarker(text: message.text, systemImage: ChatTimelineIcon.name(for: message.text))
    } else {
      messageBubble(message, showsStatus: showsStatus(message, lastOutgoingID: lastOutgoingID))
    }
  }

  private func daySeparator(for date: Date) -> some View {
    ChatTimelineMarker(text: dayLabel(for: date))
  }

  private func dayLabel(for date: Date) -> String {
    if Calendar.current.isDateInToday(date) { return "Today" }
    return date.formatted(date: .abbreviated, time: .omitted)
  }

  @ViewBuilder
  private func messageBubble(_ message: ChatMessage, showsStatus: Bool) -> some View {
    VStack(alignment: message.mine ? .trailing : .leading, spacing: 2) {
      if let edits = message.edits, expandedEdits.contains(message.id) {
        EarlierVersionsStack(versions: edits.earlierVersions, mine: message.mine)
      }
      HStack(alignment: .bottom, spacing: 4) {
        if message.mine { Spacer(minLength: 48) }
        messageContent(message)
        if !message.mine { Spacer(minLength: 48) }
      }
      MessageReactions(message: message)
      HStack(spacing: 8) {
        if message.isEdited { EditedLabel(expanded: editsExpanded(message.id)) }
        MessageFooter(message: message)
      }
      if let status = message.delivery, showsStatus {
        MessageStatusLabel(
          status: status,
          readAt: session.showsReadReceipts(.direct(contact.id)) ? message.readAt : nil
        ) { retry(message) }
      }
    }
    .frame(maxWidth: .infinity, alignment: message.mine ? .trailing : .leading)
  }

  private func editsExpanded(_ id: UUID) -> Binding<Bool> {
    Binding(
      get: { expandedEdits.contains(id) },
      set: { if $0 { expandedEdits.insert(id) } else { expandedEdits.remove(id) } })
  }

  private func messageContent(_ message: ChatMessage) -> some View {
    let location = AttachmentLocation.direct(contactID: contact.id, messageID: message.id)
    return VStack(alignment: message.mine ? .trailing : .leading, spacing: 4) {
      if !message.attachments.isEmpty {
        MessageAttachmentsView(
          attachments: message.attachments, location: location, mine: message.mine,
          onOpen: { attachment in
            viewerRequest = AttachmentViewerRequest(attachment: attachment, location: location)
          },
          onRetryUpload: { retry(message) })
      }
      if message.attachments.isEmpty || !message.text.isEmpty {
        messageText(message)
      }
    }
  }

  private func retry(_ message: ChatMessage) {
    if message.attachments.contains(where: { $0.state == .uploadFailed }) {
      session.retryAttachmentUpload(messageID: message.id, contact: contact)
    } else {
      session.retryDelivery(to: contact)
    }
  }

  private func showsStatus(_ message: ChatMessage, lastOutgoingID: UUID?) -> Bool {
    message.mine && (message.delivery?.needsAttention == true || message.id == lastOutgoingID)
  }

  private func messageText(_ message: ChatMessage) -> some View {
    Group {
      if message.event == .relayRecommendation {
        RelayRecommendationMessageCard(urls: message.relayRecommendationURLs, mine: message.mine)
      } else if ContactCard.mightBeShared(message.text),
        let card = ContactCard(scanned: message.text)
      {
        ContactShareMessageCard(card: card)
      } else {
        MessageBubbleContent(message: message)
      }
    }
    .messageBubble(mine: message.mine)
    .opacity(message.delivery == .sending ? 0.6 : 1)
    .contextMenu {
      MessageContextMenu(
        message: message,
        onReact: { session.toggleReaction($0, for: message, in: contact) },
        onReply: { reply(to: message) },
        onRetry: message.mine && message.pending
          ? { session.retryDelivery(to: contact) } : nil,
        onEdit: session.canEdit(message, in: contact) ? { beginEdit(message) } : nil,
        onDeleteForEveryone: session.canDeleteForEveryone(message, in: contact)
          ? { messageToDeleteForEveryone = message } : nil,
        onDelete: session.canDeleteForMe(message) ? { messageToDelete = message } : nil)
    }
  }

  private struct ContactShareMessageCard: View {
    @Environment(SessionManager.self) private var session
    let card: ContactCard

    private var alreadyAdded: Bool {
      session.contacts.contains { $0.id == card.memberID }
    }

    var body: some View {
      VStack(alignment: .leading, spacing: 8) {
        Label("Pigeon Contact", systemImage: "person.crop.circle.badge.plus")
          .font(.caption.weight(.semibold))
        Text(card.name.isEmpty ? "Unnamed" : card.name)
          .font(.headline)
        Button(alreadyAdded ? "In Contacts" : "Add Contact") {
          _ = session.addContact(card, admission: .outgoingRequest)
        }
        .buttonStyle(.bordered)
        .disabled(alreadyAdded)
      }
      .foregroundStyle(.primary)
      .frame(minWidth: 190, alignment: .leading)
    }
  }

  private func reply(to message: ChatMessage) {
    replyTarget = message
    Task { @MainActor in
      await Task.yield()
      composerFocused = true
    }
  }
}
