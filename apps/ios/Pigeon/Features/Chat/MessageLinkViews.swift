import PigeonClientSDK
import PigeonFFI
import SwiftUI

/// A message's text with its links, email addresses, and phone numbers
/// tappable, then the sender's preview or a native card for a Pigeon link.
struct LinkedMessageBody: View {
  let text: String
  let mine: Bool
  let linkPreview: MessageLinkPreview?

  var body: some View {
    let links = MessageLinks.detect(in: text)
    VStack(alignment: .leading, spacing: 8) {
      if !text.isEmpty {
        Text(Self.underlined(MessageLinks.attributed(text, links: links)))
          .foregroundStyle(mine ? .white : .primary)
          .tint(mine ? .white : .accentColor)
      }
      if let (url, link) = Self.pigeonLink(in: links) {
        PigeonLinkCard(link: link, url: url)
      } else if let linkPreview {
        LinkPreviewCard(preview: linkPreview, mine: mine)
      }
    }
  }
  private static func underlined(_ text: AttributedString) -> AttributedString {
    var text = text
    for run in text.runs where run.link != nil {
      text[run.range].underlineStyle = .single
    }
    return text
  }

  private static func pigeonLink(in links: [MessageLink]) -> (URL, PigeonLink)? {
    for link in links {
      if let pigeonLink = PigeonLink(link.url) { return (link.url, pigeonLink) }
    }
    return nil
  }
}

/// The sender's preview of a link. The link's real host is always shown,
/// because the sender chose the title and description.
struct LinkPreviewCard: View {
  @Environment(\.openURL) private var openURL
  let preview: MessageLinkPreview
  let mine: Bool

  private var url: URL? { URL(string: preview.url) }

  var body: some View {
    Button {
      if let url { openURL(url) }
    } label: {
      LinkPreviewCardContent(preview: preview, mine: mine)
    }
    .buttonStyle(.plain)
    .accessibilityHint("Opens the link")
  }
}

struct LinkPreviewCardContent: View {
  let preview: MessageLinkPreview
  let mine: Bool

  var body: some View {
    let host = LinkHost.display(URL(string: preview.url))
    VStack(alignment: .leading, spacing: 3) {
      if !preview.siteName.isEmpty, preview.siteName.lowercased() != host.host {
        Text(preview.siteName)
          .font(.caption2.weight(.semibold))
          .textCase(.uppercase)
          .foregroundStyle(secondary)
          .lineLimit(1)
      }
      if !preview.title.isEmpty {
        Text(preview.title)
          .font(.subheadline.weight(.semibold))
          .foregroundStyle(mine ? .white : .primary)
          .lineLimit(2)
      }
      if !preview.description.isEmpty {
        Text(preview.description)
          .font(.caption)
          .foregroundStyle(secondary)
          .lineLimit(3)
      }
      LinkHostLabel(host: host.host, isUnusual: host.isUnusual, mine: mine)
        .padding(.top, 2)
    }
    .multilineTextAlignment(.leading)
    .frame(maxWidth: 260, alignment: .leading)
    .padding(10)
    .background(
      mine ? AnyShapeStyle(.white.opacity(0.16)) : AnyShapeStyle(.fill.quaternary),
      in: RoundedRectangle(cornerRadius: 12, style: .continuous)
    )
    .accessibilityElement(children: .combine)
  }

  private var secondary: AnyShapeStyle {
    mine ? AnyShapeStyle(.white.opacity(0.8)) : AnyShapeStyle(.secondary)
  }
}

struct LinkHostLabel: View {
  let host: String
  let isUnusual: Bool
  let mine: Bool

  var body: some View {
    HStack(spacing: 4) {
      Image(systemName: isUnusual ? "exclamationmark.triangle.fill" : "link")
      Text(host)
        .lineLimit(1)
        .truncationMode(.middle)
    }
    .font(.caption2.weight(.medium))
    .foregroundStyle(
      isUnusual
        ? AnyShapeStyle(mine ? .white : .orange)
        : AnyShapeStyle(mine ? .white.opacity(0.8) : .secondary)
    )
    .accessibilityLabel(isUnusual ? "\(host), unusual characters in address" : host)
  }
}

/// A Pigeon contact or group invite link, shown natively and opened in the
/// app instead of the browser.
struct PigeonLinkCard: View {
  @Environment(\.openURL) private var openURL
  let link: PigeonLink
  let url: URL

  var body: some View {
    VStack(alignment: .leading, spacing: 6) {
      Label(title, systemImage: symbol)
        .font(.caption.weight(.semibold))
      Text(detail)
        .font(.subheadline)
        .fixedSize(horizontal: false, vertical: true)
      Button(action) {
        openURL(url)
      }
      .buttonStyle(.bordered)
    }
    .foregroundStyle(.primary)
    .frame(minWidth: 190, maxWidth: 260, alignment: .leading)
    .padding(10)
    .background(.background, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
  }

  private var title: String {
    switch link {
    case .contact: "Pigeon Contact"
    case .groupInvite: "Pigeon Group Invite"
    }
  }

  private var symbol: String {
    switch link {
    case .contact: "person.crop.circle.badge.plus"
    case .groupInvite: "person.3.fill"
    }
  }

  private var detail: String {
    switch link {
    case .contact(let card):
      return card.name.isEmpty ? "Unnamed" : card.name
    case .groupInvite(let invite):
      let expiry = Date(timeIntervalSince1970: Double(invite.metadata.expiresAtMs) / 1_000)
      let joining =
        invite.metadata.publicMode
        ? "Anyone with the link can join" : "An admin approves each request"
      return "\(joining). Expires \(expiry.formatted(date: .abbreviated, time: .omitted))."
    }
  }

  private var action: String {
    switch link {
    case .contact: "View Contact"
    case .groupInvite: "View Invite"
    }
  }
}

/// Open, copy, and share for each link in a message, for its long-press menu.
struct MessageLinkMenu: View {
  @Environment(\.openURL) private var openURL
  let text: String

  var body: some View {
    ForEach(MessageLinks.detect(in: text).prefix(3)) { link in
      Section(link.text) {
        Button {
          openURL(link.url)
        } label: {
          Label(openTitle(link.kind), systemImage: openSymbol(link.kind))
        }
        MessageCopyButton(text: link.text, title: copyTitle(link.kind))
        if link.kind == .web {
          ShareLink(item: link.url) {
            Label("Share", systemImage: "square.and.arrow.up")
          }
        }
      }
    }
  }

  private func openTitle(_ kind: MessageLink.Kind) -> String {
    switch kind {
    case .web: "Open Link"
    case .email: "Send Email"
    case .phone: "Call"
    }
  }

  private func copyTitle(_ kind: MessageLink.Kind) -> String {
    switch kind {
    case .web: "Copy Link"
    case .email: "Copy Address"
    case .phone: "Copy Number"
    }
  }

  private func openSymbol(_ kind: MessageLink.Kind) -> String {
    switch kind {
    case .web: "safari"
    case .email: "envelope"
    case .phone: "phone"
    }
  }
}

/// The preview a composer will send, with a button to remove it.
struct ComposerLinkPreview: View {
  let draft: LinkPreviewDraft

  var body: some View {
    switch draft.state {
    case .loading:
      HStack(spacing: 8) {
        ProgressView().controlSize(.small)
        Text("Loading preview")
          .font(.caption)
          .foregroundStyle(.secondary)
        Spacer(minLength: 0)
        removeButton
      }
      .padding(.horizontal, 10)
      .padding(.vertical, 2)
      .background(.fill.quaternary, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
    case .ready(let preview):
      LinkPreviewCardContent(preview: preview, mine: false)
        .overlay(alignment: .topTrailing) { removeButton.padding(-8) }
    case .idle, .unavailable, .removed:
      EmptyView()
    }
  }

  private var removeButton: some View {
    Button {
      withAnimation(.snappy) { draft.remove() }
    } label: {
      Image(systemName: "xmark.circle.fill")
        .font(.body)
        .foregroundStyle(.secondary)
        .frame(width: 44, height: 44)
        .contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .accessibilityLabel("Remove link preview")
  }
}
