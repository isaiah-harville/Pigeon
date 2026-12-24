import SwiftUI

extension ChatView {
  static func dayStarts(in messages: [ChatMessage]) -> Set<UUID> {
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

  func daySeparator(for date: Date) -> some View {
    ChatTimelineMarker(text: dayLabel(for: date))
  }

  func dayLabel(for date: Date) -> String {
    if Calendar.current.isDateInToday(date) { return "Today" }
    return date.formatted(date: .abbreviated, time: .omitted)
  }
}

enum ChatInteraction {
  static func canConfigureChat(requestState: ContactRequestState) -> Bool {
    requestState == .none
  }
}

struct ChatTimelineMarker: View {
  let text: String
  var systemImage: String?

  var body: some View {
    HStack(spacing: 5) {
      if let systemImage {
        Image(systemName: systemImage)
          .font(.caption2.weight(.semibold))
      }
      Text(text)
        .font(.caption2.weight(.semibold))
        .multilineTextAlignment(.center)
    }
    .foregroundStyle(.secondary)
    .padding(.horizontal, 10)
    .padding(.vertical, 5)
    .background(.fill.quaternary, in: Capsule())
    .frame(maxWidth: .infinity, alignment: .center)
    .padding(.vertical, 4)
  }
}

enum ChatTimelineIcon {
  static func name(for text: String) -> String? {
    if text.hasPrefix("Switched to Local") { return "dot.radiowaves.left.and.right" }
    if text.hasPrefix("Switched to relay") || text == SessionManager.movedToRelaysNotice {
      return "globe"
    }
    if text.hasPrefix("Ephemeral") { return "clock.arrow.circlepath" }
    if text.hasSuffix("reported a screenshot") { return "camera.viewfinder" }
    return nil
  }
}

struct MessageFooter: View {
  let message: ChatMessage

  var body: some View {
    HStack(spacing: 4) {
      Text(message.displayDate.formatted(date: .omitted, time: .shortened))
      if message.deliveryDelay != nil {
        Image(systemName: "clock.arrow.circlepath")
        Text("received \(message.date.formatted(date: .omitted, time: .shortened))")
      }
    }
    .font(.caption2)
    .foregroundStyle(.secondary)
  }
}

struct MessageStatusLabel: View {
  let status: DeliveryStatus
  /// Set only when the chat shows read receipts.
  let readAt: Date?
  /// Nil for what can't go out again.
  let onResend: (() -> Void)?

  var body: some View {
    if let readAt, !status.needsAttention {
      line("Read \(readAt.formatted(date: .omitted, time: .shortened))", icon: "eye")
    } else {
      deliveryLine
    }
  }

  @ViewBuilder
  private var deliveryLine: some View {
    switch status {
    case .sending: line("Sending…", icon: "clock")
    case .sent: line("Sent", icon: "checkmark")
    case .delivered: line("Delivered", icon: "checkmark.circle.fill")
    case .failed, .expired:
      if let onResend {
        Button(action: onResend) {
          Label("Not delivered · Resend", systemImage: "exclamationmark.arrow.circlepath")
            .font(.caption2.weight(.semibold))
        }
        .buttonStyle(.plain)
        .foregroundStyle(.red)
        .accessibilityHint("Resend this message")
      } else {
        line("Not delivered", icon: "exclamationmark.circle")
      }
    }
  }

  private func line(_ text: String, icon: String) -> some View {
    Label(text, systemImage: icon)
      .font(.caption2)
      .foregroundStyle(.secondary)
  }
}

struct MessageBubbleContent: View {
  let message: ChatMessage

  var body: some View {
    VStack(alignment: .leading, spacing: 4) {
      if let replySnippet = message.replySnippet {
        ReplyBubblePreview(text: replySnippet, mine: message.mine)
      }
      LinkedMessageBody(text: message.text, mine: message.mine, linkPreview: message.linkPreview)
    }
  }
}

struct ReplyBubblePreview: View {
  let text: String
  let mine: Bool

  var body: some View {
    HStack(spacing: 5) {
      RoundedRectangle(cornerRadius: 2, style: .continuous)
        .fill(mine ? .white.opacity(0.75) : Color.accentColor)
        .frame(width: 3, height: 14)
      Text(text)
        .font(.caption2)
        .lineLimit(2)
        .foregroundStyle(mine ? .white.opacity(0.9) : .secondary)
    }
    .padding(.horizontal, 7)
    .padding(.vertical, 3)
    .background(
      mine ? AnyShapeStyle(.white.opacity(0.14)) : AnyShapeStyle(.fill.quaternary),
      in: RoundedRectangle(cornerRadius: 6)
    )
  }
}

struct MessageReactions: View {
  let message: ChatMessage

  var body: some View {
    if message.personalReaction != nil || !message.otherReactions.isEmpty {
      HStack(spacing: 4) {
        if let personalReaction = message.personalReaction {
          ReactionChip(reaction: personalReaction, personal: true)
        }
        ForEach(Array(message.otherReactions.enumerated()), id: \.offset) { _, reaction in
          ReactionChip(reaction: reaction, personal: false)
        }
      }
    }
  }
}

struct ReactionChip: View {
  let reaction: String
  let personal: Bool

  var body: some View {
    Text(reaction)
      .font(.caption)
      .lineLimit(1)
      .padding(.horizontal, 7)
      .padding(.vertical, 3)
      .background(
        personal ? AnyShapeStyle(Color.accentColor) : AnyShapeStyle(.fill.tertiary),
        in: Capsule()
      )
      .foregroundStyle(personal ? .white : .primary)
  }
}

struct MessageContextMenu: View {
  let message: ChatMessage
  let onReact: (String) -> Void
  var onReply: (() -> Void)?
  var onRetry: (() -> Void)?
  var onEdit: (() -> Void)?
  var onDeleteForEveryone: (() -> Void)?
  var onDelete: (() -> Void)?

  var body: some View {
    if !message.pending {
      QuickReactions(onReact: onReact)
    }
    if let onRetry {
      Button {
        onRetry()
      } label: {
        Label("Retry now", systemImage: "arrow.clockwise")
      }
    }
    if let onReply {
      Button(action: onReply) {
        Label("Reply", systemImage: "arrowshape.turn.up.left")
      }
    }
    if let onEdit {
      Button(action: onEdit) {
        Label("Edit", systemImage: "pencil")
      }
    }
    MessageCopyButton(text: message.text)
    MessageLinkMenu(text: message.text)
    Menu {
      MessageDetailMenu(message: message)
    } label: {
      Label("Details", systemImage: "info.circle")
    }
    if let onDeleteForEveryone {
      Button(role: .destructive, action: onDeleteForEveryone) {
        Label("Delete for Everyone", systemImage: "trash.slash")
      }
    }
    if let onDelete {
      Button(role: .destructive, action: onDelete) {
        Label("Delete for Me", systemImage: "trash")
      }
    }
  }
}

extension ChatMessage {
  var replySnippetText: String {
    let text = self.text.replacingOccurrences(of: "\n", with: " ")
    return text.count > 72 ? String(text.prefix(72)) + "..." : text
  }

  var displayDate: Date { sentAt ?? date }

  var deliveryDelay: TimeInterval? {
    guard !mine, let sentAt else { return nil }
    let delay = date.timeIntervalSince(sentAt)
    return delay > 180 ? delay : nil
  }
}

struct MessageDetailMenu: View {
  let message: ChatMessage

  var body: some View {
    if let transport = message.transport {
      Label(linkText(transport), systemImage: symbol(transport))
    }
    if message.deliveryDelay != nil {
      Text("Sent \(message.displayDate.formatted(date: .abbreviated, time: .standard))")
      Text("Received \(message.date.formatted(date: .abbreviated, time: .standard))")
    } else {
      Text(message.date.formatted(date: .abbreviated, time: .standard))
    }
  }

  private func linkText(_ channel: TransportChannel) -> String {
    let verb = message.mine ? "Sent via" : "Received via"
    switch channel {
    case .bluetooth: return "\(verb) Bluetooth"
    case .localWiFi: return "\(verb) Wi-Fi"
    case .relay(let host): return "\(verb) relay · \(host)"
    }
  }

  private func symbol(_ channel: TransportChannel) -> String {
    switch channel {
    case .bluetooth: return "dot.radiowaves.left.and.right"
    case .localWiFi: return "wifi"
    case .relay: return "globe"
    }
  }
}

struct BubbleShape: Shape {
  let mine: Bool

  func path(in rect: CGRect) -> Path {
    let radius: CGFloat = 18
    let tail: CGFloat = 5
    return Path(
      roundedRect: rect,
      cornerRadii: RectangleCornerRadii(
        topLeading: radius,
        bottomLeading: mine ? radius : tail,
        bottomTrailing: mine ? tail : radius,
        topTrailing: radius
      ))
  }
}

extension View {
  func messageBubble(mine: Bool) -> some View {
    padding(.horizontal, 13)
      .padding(.vertical, 9)
      .background(
        mine ? AnyShapeStyle(Color.accentColor) : AnyShapeStyle(.fill.tertiary),
        in: BubbleShape(mine: mine))
  }
}

struct SafetyNumberSheet: View {
  let number: String
  let name: String
  var isVerified: Bool = true
  var onVerify: (() -> Void)?
  @Environment(\.dismiss) private var dismiss

  var body: some View {
    NavigationStack {
      ScrollView { details.padding() }
        .navigationTitle("Safety Number")
        .toolbar {
          ToolbarItem(placement: .confirmationAction) {
            Button("Done") { dismiss() }
          }
        }
    }
  }

  private var details: some View {
    VStack(spacing: 16) {
      Text(explanation)
        .font(.footnote)
        .foregroundStyle(.secondary)
        .multilineTextAlignment(.center)
      Text(number)
        .font(.title3.monospaced())
        .multilineTextAlignment(.center)
      if !isVerified, let onVerify {
        Button {
          onVerify()
          dismiss()
        } label: {
          Label("Mark as Verified", systemImage: "checkmark.shield.fill")
            .frame(maxWidth: .infinity)
        }
        .buttonStyle(.borderedProminent)
        .padding(.top, 4)
      }
    }
  }

  private var explanation: String {
    """
    Compare this with \(name) in person. If the numbers match on both devices, \
    no one is intercepting your conversation.
    """
  }
}
