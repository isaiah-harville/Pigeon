import PigeonFFI
import SwiftUI

struct GroupChatView: View {
  @Environment(SessionManager.self) private var session
  let groupID: Data

  @State private var draft = ""
  @State private var sendError: String?
  @State private var showSettings = false
  @State private var isAtBottom = true
  @State private var linkPreview = LinkPreviewDraft.live()
  @FocusState private var composerFocused: Bool

  private static let bottomAnchor = "group-chat-bottom"

  private var group: PigeonGroupState? {
    session.groups.first { $0.groupID == groupID }
  }

  private var entries: [GroupChatEntry] {
    session.groupConversations[groupID]?.messages ?? []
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
      composer
    }
    .navigationBarTitleDisplayMode(.inline)
    .onAppear { session.openConversation(.group(groupID)) }
    .onDisappear { session.closeConversation(.group(groupID)) }
    .toolbar { toolbar }
    .sheet(isPresented: $showSettings) { GroupSettingsView(groupID: groupID) }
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
          Color.clear
            .frame(height: 1)
            .id(Self.bottomAnchor)
            .onAppear { isAtBottom = true }
            .onDisappear { isAtBottom = false }
        }
        .padding()
      }
      .scrollDismissesKeyboard(.interactively)
      .onAppear { scrollToLatest(proxy) }
      .onChange(of: entries.count) {
        guard isAtBottom || entries.last?.mine == true else { return }
        scrollToLatest(proxy, animated: true)
      }
    }
  }

  @ViewBuilder
  private func entryView(_ entry: GroupChatEntry) -> some View {
    switch entry.content {
    case .message(let text, _):
      messageView(text, entry: entry)

    case .status(let status):
      ChatTimelineMarker(text: statusLabel(status))

    case .securityWarning(let code, let evidenceID):
      securityWarning(code: code, evidenceID: evidenceID)
    }
  }

  private func messageView(_ text: String, entry: GroupChatEntry) -> some View {
    VStack(alignment: entry.mine ? .trailing : .leading, spacing: 3) {
      if !entry.mine {
        Text(displayName(for: entry.senderIdentity))
          .font(.caption.weight(.semibold))
          .foregroundStyle(.secondary)
      }
      HStack {
        if entry.mine { Spacer(minLength: 48) }
        LinkedMessageBody(text: text, mine: entry.mine, linkPreview: entry.linkPreview)
          .messageBubble(mine: entry.mine)
          .contextMenu { MessageLinkMenu(text: text) }
        if !entry.mine { Spacer(minLength: 48) }
      }
      if entry.mine, let delivery = entry.delivery {
        Text(deliveryLabel(delivery))
          .font(.caption2)
          .foregroundStyle(delivery.state == .failed ? .red : .secondary)
      }
    }
    .frame(maxWidth: .infinity, alignment: entry.mine ? .trailing : .leading)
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
      composerRow
    }
    .padding(.horizontal)
    .padding(.vertical, 8)
    .background(.bar)
    .animation(.snappy, value: linkPreview.state)
    .onChange(of: draft) { _, text in linkPreview.update(for: text) }
  }

  private var composerRow: some View {
    HStack(alignment: .bottom, spacing: 8) {
      TextField("Message", text: $draft, axis: .vertical)
        .lineLimit(1...5)
        .focused($composerFocused)
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .background(.fill.tertiary, in: Capsule())
      Button {
        send()
      } label: {
        Image(systemName: "arrow.up.circle.fill")
          .font(.system(size: 32))
          .frame(width: 44, height: 44)
          .contentShape(Rectangle())
      }
      .disabled(!canSend)
      .accessibilityLabel("Send message")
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

  private var canSend: Bool {
    guard let group else { return false }
    return !group.dissolved && group.memberIdentities.contains(session.myID)
      && !draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
      && draft.utf8.count <= SessionManager.maximumGroupMessageBytes
  }

  private var errorBinding: Binding<Bool> {
    Binding(get: { sendError != nil }, set: { if !$0 { sendError = nil } })
  }

  private func send() {
    guard let group else { return }
    let text = draft.trimmingCharacters(in: .whitespacesAndNewlines)
    do {
      try session.sendGroupMessage(
        text, in: group, replyToMessageID: nil, linkPreview: linkPreview.preview(for: text))
      draft = ""
      linkPreview.reset()
    } catch {
      sendError =
        "Pigeon kept the message local because it could not durably stage the encrypted group send."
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

  private func deliveryLabel(_ delivery: GroupDeliverySummary) -> String {
    switch delivery.state {
    case .sending: return "Sending…"
    case .sent: return "Sent"
    case .deliveredTo: return "Delivered to \(delivery.deliveredCount) of \(delivery.intendedCount)"
    case .delivered: return "Delivered"
    case .failed: return "Not delivered"
    case .expired: return "Delivery expired"
    }
  }
}
