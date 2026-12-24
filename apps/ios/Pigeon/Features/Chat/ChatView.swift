import PigeonClientSDK
import SwiftUI

struct ChatView: View {
  @Environment(SessionManager.self) private var session
  private let opened: Contact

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
  @State private var changeError: String?
  @State private var expandedEdits: Set<UUID> = []
  @State private var isAtBottom = true
  @State private var linkPreview = LinkPreviewDraft.live()
  @State private var attachments = ComposerAttachments()
  @State private var media = ChatMediaPresentation()
  @State private var jumpTarget: UUID?
  @FocusState private var composerFocused: Bool

  private static let bottomAnchor = "chat-bottom"

  init(contact: Contact) { opened = contact }

  /// The contact gets another id when they link a second device, also while
  /// this chat is open.
  private var contact: Contact { session.knownContact(opened.id) ?? opened }

  var body: some View {
    chatLayout
      .navigationBarTitleDisplayMode(.inline)
      .onAppear {
        session.openConversation(.direct(contact.id))
        if let shared = session.takeSharedDraft(for: contact.id) { draft = shared }
      }
      .onDisappear { session.closeConversation(.direct(contact.id)) }
      .onChange(of: session.isEphemeral(contact)) {
        if let replyTarget, session.quote(of: replyTarget, to: contact) == nil {
          self.replyTarget = nil
        }
      }
      .toolbar { chatToolbar }
      .modifier(ChatContactActions(
        contact: contact, showInfo: $showContactInfo, confirmBlock: $confirmBlock))
      .deleteForMeConfirmation(
        from: session.deletionReach,
        isPresented: Binding(
          get: { messageToDelete != nil }, set: { if !$0 { messageToDelete = nil } })
      ) {
        if let messageToDelete {
          if replyTarget?.id == messageToDelete.id { replyTarget = nil }
          session.deleteForMe(messageToDelete, in: contact)
        }
      }
      .deleteForEveryoneConfirmation(isPresented: Binding(
        get: { messageToDeleteForEveryone != nil },
        set: { if !$0 { messageToDeleteForEveryone = nil } })) {
        if let messageToDeleteForEveryone {
          deleteForEveryone(messageToDeleteForEveryone)
        }
      }
      .modifier(MessageChangeErrorAlert(message: $changeError))
      .onChange(of: draft) { _, text in
        if editTarget == nil { session.draftChanged(text, in: .direct(contact.id)) }
      }
      .chatMedia(
        $media, photos: session.chatPhotos(with: contact), senderName: session.senderName
      ) { jumpTarget = UUID(uuidString: $0.messageID) }
      .sheet(isPresented: $showSafetyNumber) {
        SafetyNumberSheet(contact: contact)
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
      .modifier(ScrollJump(target: $jumpTarget, proxy: proxy))
    }
  }

  private var typers: [Data] { session.typers(in: .direct(contact.id)) }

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
        saveEdit(editTarget, to: text)
      } else {
        send(text, reply: reply, preview: preview)
      }
    }
  }

  /// A message with attachments goes without a link preview: a preview's
  /// image must name one of the message's own attachments.
  private func send(_ text: String, reply: ChatMessage?, preview: MessageLinkPreview?) -> Bool {
    guard !attachments.isEmpty else {
      session.send(
        text, answering: reply, linkPreview: preview, to: contact)
      return true
    }
    let includeLocation = attachments.includeLocation
    do {
      try session.send(
        text, attachments: attachments.take(), includingLocation: includeLocation,
        answering: reply, to: contact)
      return true
    } catch {
      attachments.error = error.localizedDescription
      return false
    }
  }

  private func saveEdit(_ message: ChatMessage, to text: String) -> Bool {
    guard session.edit(message, to: text, in: contact) else {
      changeError = "Pigeon could not save the edit. Messages can be edited for 15 minutes."
      return false
    }
    editTarget = nil
    return true
  }

  private func deleteForEveryone(_ message: ChatMessage) {
    guard !session.deleteForEveryone(message, in: contact) else { return }
    changeError =
      "Pigeon could not delete the message for everyone. It may be too old to delete."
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
    ChatRelayMenuSections(contact: contact)
    Section {
      Button("Photos", systemImage: "photo.on.rectangle") { media.showsPhotos = true }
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
      ChatTimelineMarker(
        text: message.text,
        systemImage: message.event == .devices
          ? "laptopcomputer.and.iphone" : ChatTimelineIcon.name(for: message.text))
    } else {
      messageBubble(message, showsStatus: showsStatus(message, lastOutgoingID: lastOutgoingID))
    }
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
          readAt: session.showsReadReceipts(.direct(contact.id)) ? message.readAt : nil,
          onResend: session.canResend(message, to: contact) ? { retry(message) } : nil)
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
          onOpen: { media.open($0, at: location) },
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
      session.resend(message, to: contact)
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
        onReply: session.quote(of: message, to: contact) == nil ? nil : { reply(to: message) },
        onRetry: message.pending && session.canResend(message, to: contact)
          ? { retry(message) } : nil,
        onEdit: session.canEdit(message, in: contact) ? { beginEdit(message) } : nil,
        onDeleteForEveryone: session.canDeleteForEveryone(message, in: contact)
          ? { messageToDeleteForEveryone = message } : nil,
        onDelete: session.canDeleteForMe(message) ? { messageToDelete = message } : nil)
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
