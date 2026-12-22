import SwiftUI

/// Shown instead of the app while this phone still has a classical identity.
/// Pigeon builds no services, and so sends nothing, until the user confirms.
struct IdentityUpgradeView: View {
  let cancelsMove: Bool
  let upgrade: @MainActor () async throws -> Void

  @State private var flow = IdentityUpgradeFlow.notice

  var body: some View {
    Group {
      if flow == .paused {
        pausedContent
      } else {
        noticeContent
      }
    }
    .animation(.easeOut(duration: 0.2), value: flow == .paused)
    .confirmationDialog(
      "Erase Pigeon data on this phone?",
      isPresented: Binding(
        get: { flow == .confirming },
        set: { presented in
          guard !presented else { return }
          // A dialog button's action may run after this, so let it land first.
          Task { @MainActor in send(.cancel) }
        }),
      titleVisibility: .visible
    ) {
      Button("Erase and Create Identity", role: .destructive) { send(.confirm) }
      Button("Cancel", role: .cancel) {}
    } message: {
      Text(
        "Your contacts, chats, message history, and groups will be deleted and a new "
          + "identity created. This can't be undone.")
    }
  }

  private var noticeContent: some View {
    ScrollView {
      VStack(alignment: .leading, spacing: 24) {
        header
        VStack(alignment: .leading, spacing: 20) {
          ForEach(Self.changes(cancelsMove: cancelsMove)) { change in
            UpgradeChangeRow(change: change)
          }
        }
      }
      .padding(.horizontal, 24)
      .padding(.vertical, 32)
      .frame(maxWidth: 560, alignment: .leading)
      .frame(maxWidth: .infinity)
    }
    .safeAreaInset(edge: .bottom) { noticeActions }
  }

  private var header: some View {
    VStack(alignment: .leading, spacing: 12) {
      Image(systemName: "key.horizontal")
        .font(.system(size: 40, weight: .semibold))
        .foregroundStyle(.tint)
        .accessibilityHidden(true)
      Text("Pigeon needs a new identity")
        .font(.largeTitle.bold())
        .accessibilityAddTraits(.isHeader)
      Text(
        "Pigeon now uses post-quantum cryptography. Your identity was made with older keys "
          + "that this version can't use, so Pigeon won't send or receive anything until "
          + "you create a new one."
      )
      .font(.body)
      .foregroundStyle(.secondary)
    }
  }

  private var noticeActions: some View {
    VStack(spacing: 12) {
      if flow == .failed {
        Label(
          "Pigeon couldn't finish the upgrade. Try again.",
          systemImage: "exclamationmark.triangle.fill"
        )
        .font(.footnote)
        .foregroundStyle(.red)
        .frame(maxWidth: .infinity, alignment: .leading)
      }
      Button {
        send(.requestUpgrade)
      } label: {
        Group {
          if flow == .upgrading {
            ProgressView()
          } else {
            Text("Create New Identity")
          }
        }
        .frame(maxWidth: .infinity, minHeight: 28)
      }
      .buttonStyle(.borderedProminent)
      .disabled(flow == .upgrading)
      Button("Not Now") { send(.decline) }
        .disabled(flow == .upgrading)
    }
    .padding(.horizontal, 24)
    .padding(.top, 12)
    .padding(.bottom, 8)
    .frame(maxWidth: 560)
    .frame(maxWidth: .infinity)
    .background(.bar)
  }

  private var pausedContent: some View {
    VStack(spacing: 16) {
      Spacer()
      Image(systemName: "pause.circle")
        .font(.system(size: 48, weight: .semibold))
        .foregroundStyle(.secondary)
        .accessibilityHidden(true)
      Text("Pigeon is paused")
        .font(.title2.weight(.semibold))
        .accessibilityAddTraits(.isHeader)
      Text(
        "Pigeon won't send or receive messages with your old identity, because its keys "
          + "aren't post-quantum. Nothing has been deleted."
      )
      .font(.body)
      .foregroundStyle(.secondary)
      .multilineTextAlignment(.center)
      Button("Review Upgrade") { send(.review) }
        .buttonStyle(.bordered)
        .padding(.top, 8)
      Spacer()
    }
    .padding(.horizontal, 32)
    .frame(maxWidth: 480)
  }

  private func send(_ event: IdentityUpgradeFlow.Event) {
    let next = flow.next(event)
    guard next != flow else { return }
    flow = next
    guard next == .upgrading else { return }
    Task {
      do {
        try await upgrade()
      } catch {
        flow = flow.next(.upgradeFailed)
      }
    }
  }
}

private struct UpgradeChange: Identifiable {
  let id: String
  let symbol: String
  let detail: String
}

extension IdentityUpgradeView {
  private static func changes(cancelsMove: Bool) -> [UpgradeChange] {
    let move = UpgradeChange(
      id: "Device move cancelled", symbol: "iphone.and.arrow.forward",
      detail: "A move between this phone and another one used the old keys and can't "
        + "finish. Pigeon cancels it and discards the identity it staged.")
    return (cancelsMove ? [move] : []) + baseChanges
  }

  private static let baseChanges = [
    UpgradeChange(
      id: "New identity", symbol: "person.badge.key",
      detail: "Pigeon creates a post-quantum identity on this phone and deletes the old one."),
    UpgradeChange(
      id: "Erased from this phone", symbol: "trash",
      detail: "Contacts, chats, message history, groups, your name, and messages that "
        + "arrived while Pigeon was closed but were never opened. The new identity can't "
        + "open them, so they can't be kept."),
    UpgradeChange(
      id: "Kept", symbol: "checkmark.circle",
      detail: "Your relay servers and app settings."),
    UpgradeChange(
      id: "Your contacts", symbol: "person.2",
      detail: "Share your new card with each contact and add theirs again. Compare safety "
        + "numbers again before you trust a chat."),
  ]
}

private struct UpgradeChangeRow: View {
  let change: UpgradeChange

  var body: some View {
    HStack(alignment: .firstTextBaseline, spacing: 14) {
      Image(systemName: change.symbol)
        .font(.body.weight(.semibold))
        .foregroundStyle(.tint)
        .frame(width: 24)
        .accessibilityHidden(true)
      VStack(alignment: .leading, spacing: 4) {
        Text(change.id).font(.headline)
        Text(change.detail)
          .font(.subheadline)
          .foregroundStyle(.secondary)
          .fixedSize(horizontal: false, vertical: true)
      }
    }
    .accessibilityElement(children: .combine)
  }
}
