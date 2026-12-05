import PigeonFFI
import SwiftUI

struct GroupChatView: View {
  @Environment(SessionManager.self) private var session
  let groupID: Data

  @State private var draft = ""
  @State private var sendError: String?
  @State private var showSettings = false
  @State private var isAtBottom = true
  @State private var replyTarget: GroupChatEntry?
  @State private var entryToDelete: GroupChatEntry?
  @State private var revealedBlockedIDs: Set<String> = []
  @State private var entryToDeleteForEveryone: GroupChatEntry?
  @State private var editTarget: GroupChatEntry?
  @State private var expandedEdits: Set<String> = []
  @State private var linkPreview = LinkPreviewDraft.live()
  @State private var attachments = ComposerAttachments()
  @State private var viewerRequest: AttachmentViewerRequest?
  @FocusState private var composerFocused: Bool

  private static let bottomAnchor = "group-chat-bottom"

  private var group: PigeonGroupState? {
    session.groups.first { $0.groupID == groupID }
  }

  private var entries: [GroupChatEntry] {
    session.groupConversations[groupID]?.visibleMessages ?? []
  }

  var body: some View {
    VStack(spacing: 0) {
      if let group, group.dissolved {
        Label("This group was dissolved", systemImage: "exclamationmark.lock.fill")
          .font(.callout.weight(.semibold))
          .foregroundStyle(.red)
          .padding(10)
          .frame(maxWidth: .infinity)
          .background(.red.opacity(0.1))
      }
      timeline
      if let editTarget, case .message(let text, _) = editTarget.content {
        EditingComposerBanner(original: text, onCancel: cancelEdit)
          .padding(.horizontal)
          .padding(.top, 6)
          .background(.bar)
      } else if let replyTarget, case .message(let text, _) = replyTarget.content {
        GroupReplyComposerPreview(
          name: replyTarget.mine
            ? "yourself" : replyTarget.senderIdentity.map(session.groupMemberName) ?? "Pigeon",
          text: text
        ) { self.replyTarget = nil }
        .background(.bar)
      }
      composer
    }
    .deleteForMeConfirmation(
      isPresented: Binding(
        get: { entryToDelete != nil }, set: { if !$0 { entryToDelete = nil } })
    ) {
      if let entryToDelete { session.deleteGroupMessageForMe(entryToDelete.id, in: groupID) }
    }
    .deleteForEveryoneConfirmation(
      isPresented: Binding(
        get: { entryToDeleteForEveryone != nil },
        set: { if !$0 { entryToDeleteForEveryone = nil } })
    ) {
      if let entryToDeleteForEveryone { deleteForEveryone(entryToDeleteForEveryone) }
    }
    .onChange(of: draft) { _, text in
      if editTarget == nil { session.draftChanged(text, in: .group(groupID)) }
    }
    .navigationBarTitleDisplayMode(.inline)
    .onAppear {
      session.openConversation(.group(groupID))
      if let shared = session.takeSharedDraft(for: groupID) { draft = shared }
    }
    .onDisappear { session.closeConversation(.group(groupID)) }
    .toolbar { toolbar }
    .sheet(isPresented: $showSettings) { GroupSettingsView(groupID: groupID) }
    .attachmentViewer($viewerRequest)
    .dropDestination(for: PickedMedia.self) { items, _ in
      guard canCompose else { return false }
      attachments.add(dropped: items)
      return true
    }
    .alert("Message Not Sent", isPresented: errorBinding) {
      Button("OK", role: .cancel) {}
    } message: {
      Text(sendError ?? "The message could not be sent.")
    }
  }
}

extension GroupChatView {
  private var timeline: some View {
    ScrollViewReader { proxy in
      ScrollView {
        LazyVStack(spacing: 8) {
          ForEach(entries) { entry in
            entryView(entry).id(entry.id)
          }
          TimelineTail(
            typing: !typers.isEmpty, typingNames: typers.map(session.groupMemberName),
            anchor: Self.bottomAnchor, isAtBottom: $isAtBottom)
        }
        .padding()
      }
      .scrollDismissesKeyboard(.interactively)
      .onAppear { scrollToLatest(proxy) }
      .onChange(of: entries.count) {
        guard isAtBottom || entries.last?.mine == true else { return }
        scrollToLatest(proxy, animated: true)
      }
      .onChange(of: typers.isEmpty) {
        guard isAtBottom else { return }
        scrollToLatest(proxy, animated: true)
      }
    }
  }

  private var typers: [Data] { session.typers(in: .group(groupID)) }

  @ViewBuilder
  private func entryView(_ entry: GroupChatEntry) -> some View {
    switch entry.content {
    case .message where isCollapsed(entry):
      BlockedGroupMessageBubble { revealedBlockedIDs.insert(entry.id) }

    case .message(let text, let replyToMessageID):
      GroupMessageBubble(
        entry: entry, text: text, replyToMessageID: replyToMessageID, groupID: groupID,
        onReply: { reply(to: entry) }, onEdit: { beginEdit(entry, text: text) },
        onDeleteForEveryone: { entryToDeleteForEveryone = entry },
        onDelete: { entryToDelete = entry }, editsExpanded: editsExpanded(entry.id),
        onOpen: { attachment in
          viewerRequest = AttachmentViewerRequest(
            attachment: attachment, location: .group(groupID: groupID, entryID: entry.id))
        },
        onReact: canCompose ? { react($0, to: entry) } : nil)

    case .deleted:
      DeletedMessageBubble(mine: entry.mine)

    case .deletedForEveryone:
      DeletedForEveryoneBubble(mine: entry.mine)

    case .status(let status):
      ChatTimelineMarker(text: statusLabel(status))

    case .securityWarning(let code, let evidenceID):
      securityWarning(code: code, evidenceID: evidenceID)
    }
  }

  private func isCollapsed(_ entry: GroupChatEntry) -> Bool {
    session.isFromBlockedMember(entry) && !revealedBlockedIDs.contains(entry.id)
  }

  private func securityWarning(code: UInt32, evidenceID: Data) -> some View {
    let evidence = evidenceID.prefix(6).hexEncoded
    return Label {
      VStack(alignment: .leading, spacing: 2) {
        Text("Group security warning").font(.callout.weight(.bold))
        Text("Code \(code) · evidence \(evidence)")
          .font(.caption.monospaced())
      }
    } icon: {
      Image(systemName: "exclamationmark.shield.fill")
    }
    .foregroundStyle(.red)
    .padding(10)
    .frame(maxWidth: .infinity, alignment: .leading)
    .background(.red.opacity(0.1), in: RoundedRectangle(cornerRadius: 12))
  }

  private var composer: some View {
    VStack(spacing: 6) {
      ComposerLinkPreview(draft: linkPreview)
        .frame(maxWidth: .infinity, alignment: .leading)
      ComposerAttachmentBar(attachments: attachments)
      if let error = attachments.error {
        Text(error)
          .font(.caption)
          .foregroundStyle(.red)
          .frame(maxWidth: .infinity, alignment: .leading)
          .onTapGesture { attachments.error = nil }
      }
      composerRow
    }
    .padding(.horizontal)
    .padding(.vertical, 8)
    .background(.bar)
    .animation(.snappy, value: linkPreview.state)
    .onChange(of: draft) { _, text in linkPreview.update(for: text) }
  }

  private var composerRow: some View {
    HStack(alignment: .bottom, spacing: 4) {
      AttachButton(attachments: attachments, enabled: canCompose)
      TextField("Message", text: $draft, axis: .vertical)
        .lineLimit(1...5)
        .focused($composerFocused)
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .background(.fill.tertiary, in: Capsule())
      Button {
        send()
      } label: {
        Image(systemName: editTarget == nil ? "arrow.up.circle.fill" : "checkmark.circle.fill")
          .font(.system(size: 32))
          .frame(width: 44, height: 44)
          .contentShape(Rectangle())
      }
      .disabled(!canSend)
      .accessibilityLabel(editTarget == nil ? "Send message" : "Save edit")
    }
  }

  @ToolbarContentBuilder
  private var toolbar: some ToolbarContent {
    ToolbarItem(placement: .principal) {
      if let group {
        Button {
          showSettings = true
        } label: {
          HStack(spacing: 7) {
            Avatar(mark: .group, seed: group.groupID, size: 30)
            Text(group.name).font(.headline).lineLimit(1)
          }
        }
        .buttonStyle(.plain)
      }
    }
    ToolbarItem(placement: .primaryAction) {
      Button {
        showSettings = true
      } label: {
        Image(systemName: "info.circle")
      }
      .accessibilityLabel("Group settings")
    }
  }

  private func editsExpanded(_ id: String) -> Binding<Bool> {
    Binding(
      get: { expandedEdits.contains(id) },
      set: { if $0 { expandedEdits.insert(id) } else { expandedEdits.remove(id) } })
  }

  private func beginEdit(_ entry: GroupChatEntry, text: String) {
    replyTarget = nil
    editTarget = entry
    draft = text
    composerFocused = true
  }

  private func cancelEdit() {
    editTarget = nil
    draft = ""
  }

  private func deleteForEveryone(_ entry: GroupChatEntry) {
    do {
      try session.deleteGroupMessageForEveryone(entry, in: groupID)
    } catch {
      sendError = "Pigeon could not delete the message for everyone. It may be too old to delete."
    }
  }

  private var canCompose: Bool {
    guard let group else { return false }
    return !group.dissolved && group.memberIdentities.contains(session.myID)
  }

  private var canSend: Bool {
    let hasText = !draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    return canCompose && !attachments.isBusy && (hasText || !attachments.isEmpty)
      && draft.utf8.count <= SessionManager.maximumGroupMessageBytes
  }

  private var errorBinding: Binding<Bool> {
    Binding(get: { sendError != nil }, set: { if !$0 { sendError = nil } })
  }

  private func send() {
    guard let group else { return }
    let text = draft.trimmingCharacters(in: .whitespacesAndNewlines)
    if let editTarget {
      saveEdit(editTarget, text: text)
      return
    }
    guard attachments.isEmpty else {
      sendWithAttachments(text, in: group)
      return
    }
    do {
      try session.sendGroupMessage(
        text, in: group, replyToMessageID: replyTarget?.id,
        linkPreview: linkPreview.preview(for: text))
      draft = ""
      replyTarget = nil
      linkPreview.reset()
    } catch {
      sendError =
        "Pigeon kept the message local because it could not durably stage the encrypted group send."
    }
  }

  private func react(_ emoji: String, to entry: GroupChatEntry) {
    do {
      try session.toggleGroupReaction(emoji, to: entry, in: groupID)
    } catch {
      sendError = "Pigeon could not stage the encrypted reaction, so it was not sent."
    }
  }

  /// A message with attachments goes without a link preview: a preview's
  /// image must name one of the message's own attachments.
  private func sendWithAttachments(_ text: String, in group: PigeonGroupState) {
    let includeLocation = attachments.includeLocation
    do {
      try session.sendGroupMessage(
        text, attachments: attachments.take(), includingLocation: includeLocation, in: group,
        replyToMessageID: replyTarget?.id)
      draft = ""
      replyTarget = nil
      linkPreview.reset()
    } catch {
      attachments.error = error.localizedDescription
    }
  }

  private func scrollToLatest(_ proxy: ScrollViewProxy, animated: Bool = false) {
    if animated {
      withAnimation { proxy.scrollTo(Self.bottomAnchor, anchor: .bottom) }
    } else {
      proxy.scrollTo(Self.bottomAnchor, anchor: .bottom)
    }
  }

  private func displayName(for identity: Data?) -> String {
    guard let identity else { return "Pigeon" }
    return session.groupMemberName(identity)
  }

  private func statusLabel(_ status: GroupStatusEvent) -> String {
    switch status {
    case .created(let owner): return "\(displayName(for: owner)) created the group"
    case .memberAdded(let actor, let subject):
      return "\(displayName(for: actor)) added \(displayName(for: subject))"
    case .memberRemoved(let actor, let subject):
      return "\(displayName(for: actor)) removed \(displayName(for: subject))"
    case .memberLeft(_, let subject): return "\(displayName(for: subject)) left the group"
    case .adminPromoted(let actor, let subject):
      return "\(displayName(for: actor)) made \(displayName(for: subject)) an admin"
    case .adminDemoted(let actor, let subject):
      return "\(displayName(for: actor)) removed \(displayName(for: subject)) as admin"
    case .nameChanged(let actor, let name):
      return "\(displayName(for: actor)) changed the group name to \(name)"
    case .meshChanged(let actor, let enabled):
      return "\(displayName(for: actor)) turned local mesh \(enabled ? "on" : "off")"
    case .relayChanged(let actor, _): return "\(displayName(for: actor)) changed the group relay"
    case .dissolved(let actor): return "\(displayName(for: actor)) dissolved the group"
    case .inviteeNotAdded(let subject, let reason):
      return "\(displayName(for: subject)) could not be added: \(reason)"
    }
  }

  private func reply(to entry: GroupChatEntry) {
    replyTarget = entry
    Task { @MainActor in
      await Task.yield()
      composerFocused = true
    }
  }

  private func saveEdit(_ entry: GroupChatEntry, text: String) {
    do {
      try session.editGroupMessage(entry, to: text, in: groupID)
      editTarget = nil
      draft = ""
    } catch {
      sendError = "Pigeon could not save the edit. Messages can be edited for 15 minutes."
    }
  }
}
