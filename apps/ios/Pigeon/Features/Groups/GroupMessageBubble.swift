import SwiftUI

/// One group message: sender, quoted reply, text, reactions, delivery, and its
/// context menu.
struct GroupMessageBubble: View {
  @Environment(SessionManager.self) private var session
  let entry: GroupChatEntry
  let text: String
  let replyToMessageID: String?
  let groupID: Data
  /// Nil where nobody can write any more.
  let onReply: (() -> Void)?
  let onEdit: () -> Void
  let onDeleteForEveryone: () -> Void
  let onDelete: () -> Void
  @Binding var editsExpanded: Bool
  let onOpen: (MessageAttachment) -> Void
  /// Nil when this user cannot send to the group.
  var onReact: ((String) -> Void)?

  var body: some View {
    VStack(alignment: entry.mine ? .trailing : .leading, spacing: 3) {
      if !entry.mine {
        Text(entry.sender.map(session.groupMemberName) ?? "Pigeon")
          .font(.caption.weight(.semibold))
          .foregroundStyle(.secondary)
      }
      if let edits = entry.edits, editsExpanded {
        EarlierVersionsStack(versions: edits.earlierVersions, mine: entry.mine)
      }
      HStack {
        if entry.mine { Spacer(minLength: 48) }
        content
        if !entry.mine { Spacer(minLength: 48) }
      }
      let reactions = session.reactionsFromUnblockedMembers(entry.reactions)
      if !reactions.isEmpty {
        GroupReactionsRow(reactions: reactions)
      }
      if entry.edits != nil {
        EditedLabel(expanded: $editsExpanded)
      }
      status
    }
    .frame(maxWidth: .infinity, alignment: entry.mine ? .trailing : .leading)
  }

  @ViewBuilder
  private var status: some View {
    if entry.mine, !entry.readers.isEmpty, session.showsReadReceipts(.group(groupID)) {
      Text("Read by \(session.peopleCount(entry.readers))")
        .font(.caption2)
        .foregroundStyle(.secondary)
    } else if entry.mine, let delivery = entry.delivery {
      Text(Self.deliveryLabel(delivery))
        .font(.caption2)
        .foregroundStyle(delivery.state == .failed ? .red : .secondary)
    }
  }

  private var content: some View {
    VStack(alignment: entry.mine ? .trailing : .leading, spacing: 4) {
      if !entry.attachments.isEmpty {
        MessageAttachmentsView(
          attachments: entry.attachments,
          location: .group(groupID: groupID, entryID: entry.id), mine: entry.mine,
          onOpen: onOpen
        ) {
          session.retryGroupAttachmentUpload(entryID: entry.id, groupID: groupID)
        }
      }
      if entry.attachments.isEmpty || !text.isEmpty || replyToMessageID != nil {
        bubble
      }
    }
  }

  private var bubble: some View {
    VStack(alignment: .leading, spacing: 4) {
      if let replyToMessageID {
        ReplyBubblePreview(
          text: session.groupQuote(replyToMessageID, in: groupID) ?? "Message unavailable",
          mine: entry.mine)
      }
      LinkedMessageBody(text: text, mine: entry.mine, linkPreview: entry.linkPreview)
    }
    .messageBubble(mine: entry.mine)
    .contextMenu {
      if let onReact {
        QuickReactions(onReact: onReact)
      }
      if let onReply {
        Button(action: onReply) {
          Label("Reply", systemImage: "arrowshape.turn.up.left")
        }
      }
      if session.canEditGroupMessage(entry, in: groupID) {
        Button(action: onEdit) {
          Label("Edit", systemImage: "pencil")
        }
      }
      MessageCopyButton(text: text)
      MessageLinkMenu(text: text)
      if session.canDeleteGroupMessageForEveryone(entry, in: groupID) {
        Button(role: .destructive, action: onDeleteForEveryone) {
          Label("Delete for Everyone", systemImage: "trash.slash")
        }
      }
      Button(role: .destructive, action: onDelete) {
        Label("Delete for Me", systemImage: "trash")
      }
    }
  }

  static func deliveryLabel(_ delivery: GroupDeliverySummary) -> String {
    switch delivery.state {
    case .sending: "Sending…"
    case .sent: "Sent"
    case .deliveredTo: "Delivered to \(delivery.deliveredCount) of \(delivery.intendedCount)"
    case .delivered: "Delivered"
    case .failed: "Not delivered"
    case .expired: "Delivery expired"
    }
  }
}

/// Reactions on a group message, one chip per emoji with its count.
struct GroupReactionsRow: View {
  let reactions: [Data: String]

  private var counts: [(emoji: String, count: Int)] {
    Dictionary(grouping: reactions.values) { $0 }
      .map { ($0.key, $0.value.count) }
      .sorted { $0.count == $1.count ? $0.emoji < $1.emoji : $0.count > $1.count }
  }

  var body: some View {
    HStack(spacing: 4) {
      ForEach(counts, id: \.emoji) { item in
        Text(item.count > 1 ? "\(item.emoji) \(item.count)" : item.emoji)
          .font(.caption)
          .padding(.horizontal, 6)
          .padding(.vertical, 2)
          .background(.fill.tertiary, in: Capsule())
      }
    }
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(
      "Reactions: " + counts.map { "\($0.emoji) \($0.count)" }.joined(separator: ", "))
  }
}

/// A group message this device deleted.
struct DeletedMessageBubble: View {
  let mine: Bool

  var body: some View {
    HStack {
      if mine { Spacer(minLength: 48) }
      Label("You deleted this message", systemImage: "trash")
        .font(.callout.italic())
        .foregroundStyle(.secondary)
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .overlay(Capsule().strokeBorder(.quaternary))
      if !mine { Spacer(minLength: 48) }
    }
  }
}

/// The reply target shown above the group composer.
struct GroupReplyComposerPreview: View {
  let name: String
  let text: String
  let onCancel: () -> Void

  var body: some View {
    HStack(spacing: 8) {
      RoundedRectangle(cornerRadius: 2).fill(Color.accentColor).frame(width: 3)
      VStack(alignment: .leading, spacing: 1) {
        Text("Replying to \(name)").font(.caption.weight(.semibold))
        Text(text).font(.caption).foregroundStyle(.secondary).lineLimit(1)
      }
      Spacer()
      Button(action: onCancel) {
        Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary)
      }
      .accessibilityLabel("Cancel reply")
    }
    .frame(height: 36)
    .padding(.horizontal)
    .padding(.top, 6)
  }
}
