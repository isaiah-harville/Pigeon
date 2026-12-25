import PigeonClientSDK
import SwiftUI

/// Asks someone on a new phone for the messages they had on another one.
struct OldMessagesView: View {
  @Environment(SessionManager.self) private var session
  /// Nil in a build without iCloud.
  let history: CloudHistory?
  let onDone: () -> Void

  @State private var entersKey = false
  @State private var couldNotAsk = false

  var body: some View {
    NavigationStack {
      Group {
        if let history, history.mode == .on {
          FetchingOldMessages(
            history: history, hasChats: !session.restoredChats.isEmpty, onDone: onDone
          ) { entersKey = true }
        } else if !session.oldMessages.codes.isEmpty || isReceiving {
          WaitingForOldMessages(onDone: onDone)
        } else {
          question
        }
      }
      .padding()
      .navigationDestination(isPresented: $entersKey) {
        if let history { RestoreWithKeyView(history: history) }
      }
    }
  }

  private var isReceiving: Bool {
    session.oldMessages.transfers.contains { $0.direction == .receiving }
  }

  private var question: some View {
    OnboardingStep(
      systemImage: "clock.arrow.circlepath", title: "Do you have old messages?", text: explanation
    ) {
      if let problem = history?.problem { ProblemText(problem.text) }
      if couldNotAsk { ProblemText("Pigeon could not ask your other device. Try again.") }
      if let history {
        Button {
          Task { await history.turnOn() }
        } label: {
          Text("Get Them from iCloud").frame(maxWidth: .infinity)
        }
        .buttonStyle(.borderedProminent)
      }
      if session.canAskForOldMessages {
        Button {
          couldNotAsk = !session.askForOldMessages()
        } label: {
          Text("Get Them from My Other Device").frame(maxWidth: .infinity)
        }
        .buttonStyle(.bordered)
      }
      if history != nil { Button("Use My Recovery Key") { entersKey = true } }
      Button("Not Now", action: onDone)
    }
  }

  private var explanation: String {
    let iCloud =
      "If you kept your history in iCloud on another device, Pigeon can bring it here. "
      + "It then keeps this iPhone's history in iCloud too, encrypted so that neither Apple "
      + "nor we can read it. \(CloudHistory.sharedAccount)"
    let device = "Your other device can send its messages here. It asks you first."
    let ways = [history == nil ? nil : iCloud, session.canAskForOldMessages ? device : nil]
    return ways.compactMap(\.self).joined(separator: "\n\n")
  }
}

/// The other device sends them, once the user approves it there.
private struct WaitingForOldMessages: View {
  @Environment(SessionManager.self) private var session
  let onDone: () -> Void

  private var received: [HistoryTransfer] {
    session.oldMessages.transfers.filter { $0.direction == .receiving }
  }

  var body: some View {
    OnboardingStep(
      systemImage: "clock.arrow.circlepath",
      title: received.isEmpty ? "Open Pigeon on your other device" : "Your old messages",
      text: "Keep Pigeon open on both devices until they are here. It goes on while you use "
        + "Pigeon, and Menu > Devices and history shows how far it is."
    ) {
      OldMessageCodes()
      ForEach(received, id: \.self) { TransferRow(transfer: $0) }
      Button(action: onDone) {
        Text(received.isEmpty ? "Continue Without Waiting" : "Continue")
          .frame(maxWidth: .infinity)
      }
      .buttonStyle(.borderedProminent)
    }
  }
}

/// The sync goes on when the user moves on.
private struct FetchingOldMessages: View {
  private static let patience: Duration = .seconds(60)

  let history: CloudHistory
  let hasChats: Bool
  let onDone: () -> Void
  let onUseKey: () -> Void

  @State private var hasWaitedLong = false

  private var isDone: Bool { history.settings.lastSynced != nil }

  var body: some View {
    OnboardingStep(systemImage: icon, title: title, text: text) {
      if !isDone, history.problem == nil { ProgressView() }
      if history.problem == .waitingForKeys, hasWaitedLong {
        Button("Use My Recovery Key", action: onUseKey)
      }
      Button {
        onDone()
      } label: {
        Text(isDone ? "Continue" : "Continue Without Waiting").frame(maxWidth: .infinity)
      }
      .buttonStyle(.borderedProminent)
    }
    .task(id: history.problem == .waitingForKeys) {
      hasWaitedLong = false
      guard history.problem == .waitingForKeys else { return }
      hasWaitedLong = (try? await Task.sleep(for: Self.patience)) != nil
    }
  }

  private var icon: String {
    if history.problem != nil { return "exclamationmark.icloud" }
    return isDone ? (hasChats ? "checkmark.icloud" : "icloud") : "icloud.and.arrow.down"
  }

  private var title: String {
    if history.problem != nil { return "Not there yet" }
    guard isDone else { return "Getting your old messages…" }
    return hasChats ? "Your old messages are here" : "No old messages in iCloud"
  }

  private var text: String {
    if let problem = history.problem { return problem.text }
    guard isDone else { return "This can take a few minutes. It goes on while you use Pigeon." }
    guard hasChats else {
      return "Pigeon keeps this iPhone's history in iCloud from here on. You can turn that off "
        + "in Menu > Devices and history."
    }
    return "You can read them in your chat list. To write to someone again, open the chat and "
      + "tap Add contact."
  }
}

private struct OnboardingStep<Actions: View>: View {
  let systemImage: String
  let title: String
  let text: String
  @ViewBuilder let actions: Actions

  var body: some View {
    ScrollView {
      VStack(spacing: 24) {
        Image(systemName: systemImage)
          .font(.system(size: 64))
          .foregroundStyle(.tint)
          .accessibilityHidden(true)
        Text(title)
          .font(.title.bold())
          .multilineTextAlignment(.center)
        Text(text)
          .font(.callout)
          .foregroundStyle(.secondary)
          .multilineTextAlignment(.center)
        VStack(spacing: 16) { actions }
          .padding(.horizontal, 24)
      }
      .padding(.vertical, 48)
    }
    .defaultScrollAnchor(.center, for: .alignment)
    .scrollBounceBehavior(.basedOnSize)
  }
}
