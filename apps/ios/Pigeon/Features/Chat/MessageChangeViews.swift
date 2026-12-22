import SwiftUI

/// The per-chat read receipts switch in a chat's settings form.
struct ReadReceiptsSection: View {
  @Environment(SessionManager.self) private var session
  let conversation: ConversationID

  var body: some View {
    Section {
      Toggle(isOn: enabled) {
        Label("Read Receipts", systemImage: "eye")
      }
    } footer: {
      Text("When this is off, you don't send read receipts in this chat or see the ones you get.")
    }
  }

  private var enabled: Binding<Bool> {
    Binding(
      get: { session.showsReadReceipts(conversation) },
      set: { session.setReadReceipts($0, for: conversation) })
  }
}

/// "Edited" under a changed message. Tapping it shows or hides the earlier
/// versions.
struct EditedLabel: View {
  @Binding var expanded: Bool

  var body: some View {
    Button {
      withAnimation(.snappy) { expanded.toggle() }
    } label: {
      Text(expanded ? "Hide Edits" : "Edited")
        .font(.caption2.weight(.semibold))
        .foregroundStyle(.tint)
        .frame(minHeight: 28)
        .contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .accessibilityHint(expanded ? "Hides earlier versions" : "Shows earlier versions")
  }
}

/// The earlier texts of an edited message, oldest first, drawn as faded
/// bubbles above the current one.
struct EarlierVersionsStack: View {
  let versions: [String]
  let mine: Bool

  var body: some View {
    VStack(alignment: mine ? .trailing : .leading, spacing: 4) {
      ForEach(Array(versions.enumerated()), id: \.offset) { _, version in
        earlierBubble(version)
      }
    }
    .accessibilityElement(children: .combine)
    .accessibilityLabel("Earlier versions: " + versions.joined(separator: ", "))
    .transition(.opacity.combined(with: .move(edge: .bottom)))
  }

  private func earlierBubble(_ version: String) -> some View {
    let shape = BubbleShape(mine: mine)
    let text = Text(version).font(.callout).foregroundStyle(.secondary)
    return
      text
      .padding(.horizontal, 12)
      .padding(.vertical, 7)
      .background(.fill.quaternary, in: shape)
      .frame(maxWidth: .infinity, alignment: mine ? .trailing : .leading)
      .padding(mine ? .leading : .trailing, 48)
  }
}

/// A message its sender deleted for everyone.
struct DeletedForEveryoneBubble: View {
  let mine: Bool

  var body: some View {
    HStack {
      if mine { Spacer(minLength: 48) }
      Label(ChatMessage.deletedForEveryoneText, systemImage: "trash.slash")
        .font(.callout.italic())
        .foregroundStyle(.secondary)
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .overlay(Capsule().strokeBorder(.quaternary))
      if !mine { Spacer(minLength: 48) }
    }
  }
}

/// Who is typing, shown below the newest message.
struct TypingIndicatorRow: View {
  let names: [String]

  var body: some View {
    HStack(spacing: 8) {
      Image(systemName: "ellipsis")
        .font(.body.weight(.bold))
        .symbolEffect(.variableColor.iterative.dimInactiveLayers, options: .repeating)
        .foregroundStyle(.secondary)
        .padding(.horizontal, 14)
        .padding(.vertical, 11)
        .background(.fill.tertiary, in: BubbleShape(mine: false))
      if let caption {
        Text(caption)
          .font(.caption)
          .foregroundStyle(.secondary)
          .lineLimit(1)
      }
      Spacer(minLength: 48)
    }
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(caption ?? "Typing")
    .transition(.opacity)
  }

  private var caption: String? {
    switch names.count {
    case 0: nil
    case 1: "\(names[0]) is typing"
    case 2: "\(names[0]) and \(names[1]) are typing"
    default: "\(names.count) people are typing"
    }
  }
}

/// The bar above a composer while it edits a sent message.
struct EditingComposerBanner: View {
  let original: String
  let onCancel: () -> Void

  var body: some View {
    HStack(spacing: 7) {
      Image(systemName: "pencil")
        .font(.caption.weight(.semibold))
        .foregroundStyle(.tint)
      Text("Editing")
        .font(.caption2.weight(.semibold))
        .foregroundStyle(.tint)
      Text(original.replacingOccurrences(of: "\n", with: " "))
        .font(.caption2)
        .foregroundStyle(.secondary)
        .lineLimit(1)
      Spacer(minLength: 4)
      Button("Cancel", action: onCancel)
        .font(.caption.weight(.semibold))
        .frame(minHeight: 44)
        .padding(.vertical, -14)
        .accessibilityLabel("Cancel editing")
    }
    .padding(.horizontal, 9)
    .padding(.vertical, 5)
    .background(.fill.quaternary, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
  }
}

/// The end of a chat timeline: who is typing, then the anchor the chat scrolls
/// to, which also reports whether the newest message is on screen.
struct TimelineTail: View {
  let typing: Bool
  let typingNames: [String]
  let anchor: String
  @Binding var isAtBottom: Bool

  var body: some View {
    if typing {
      TypingIndicatorRow(names: typingNames)
    }
    Color.clear
      .frame(height: 1)
      .id(anchor)
      .onAppear { isAtBottom = true }
      .onDisappear { isAtBottom = false }
  }
}

/// Says that an edit or a delete for everyone was refused.
struct MessageChangeErrorAlert: ViewModifier {
  @Binding var message: String?

  func body(content: Content) -> some View {
    content.alert(
      "Message Not Changed",
      isPresented: Binding(get: { message != nil }, set: { if !$0 { message = nil } }),
      presenting: message
    ) { _ in
      Button("OK", role: .cancel) {}
    } message: { text in
      Text(text)
    }
  }
}
