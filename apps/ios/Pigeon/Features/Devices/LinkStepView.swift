import SwiftUI

/// Each step of a link after the two devices found each other. It is the same
/// on both, because the client says which one shows the code.
struct LinkStepView: View {
  @Environment(Vault.self) private var vault
  let flow: LinkFlow
  let onDone: () -> Void

  @State private var code = ""
  @State private var isConfirming = false

  var body: some View {
    switch flow.step {
    case .ready, .showOffer: EmptyView()
    case .connecting:
      LinkStepLayout(
        problem: flow.problem, systemImage: "antenna.radiowaves.left.and.right",
        title: "Connecting…",
        text: "Keep Pigeon open on both devices."
      ) { ProgressView() }
    case .showCode(let code): showCode(code)
    case .enterCode: enterCode
    case .confirm(let name): confirm(name)
    case .finishing where flow.side == .existing:
      LinkStepLayout(
        problem: flow.problem, systemImage: "antenna.radiowaves.left.and.right",
        title: "Finishing…",
        text: "Keep Pigeon open here until this is done. The new device is being told."
      ) { ProgressView() }
    case .finishing:
      LinkStepLayout(
        problem: flow.problem, systemImage: "checkmark.shield",
        title: "Confirm on your other device",
        text: "It asks whether to link this one. If you confirmed already, keep Pigeon open on "
          + "both devices for a minute."
      ) { ProgressView() }
    case .linked(let name): linked(name)
    case .ended:
      LinkStepLayout(
        problem: flow.problem, systemImage: "xmark.circle", title: "Not linked",
        text: flow.problem == nil
          ? "The code ran out, was wrong three times, or the other device canceled."
          : "Start again on both devices."
      ) {
        Button("Start Again") { flow.cancel() }.buttonStyle(.borderedProminent)
      }
    }
  }

  private func showCode(_ code: String) -> some View {
    LinkStepLayout(
      problem: flow.problem, systemImage: "ellipsis.rectangle",
      title: "Type this code on your other device",
      text: "Type it only on the device whose QR code was just scanned."
    ) {
      DeviceCodeText(code: code)
    }
  }

  private var enterCode: some View {
    LinkStepLayout(
      problem: flow.problem, systemImage: "keyboard",
      title: "Type the code that your other device shows",
      text: "If it shows none, stop. Someone else may have scanned this device's code."
    ) {
      TextField("Code", text: $code)
        .keyboardType(.numberPad)
        .font(.title2.monospacedDigit())
        .multilineTextAlignment(.center)
        .textFieldStyle(.roundedBorder)
      Button {
        flow.enter(code: code)
        code = ""
      } label: {
        Text("Continue").frame(maxWidth: .infinity)
      }
      .buttonStyle(.borderedProminent)
      .disabled(!code.contains(where: \.isNumber))
    }
  }

  private func confirm(_ name: String) -> some View {
    LinkStepLayout(
      problem: flow.problem, systemImage: "laptopcomputer.and.iphone", title: "Link “\(name)”?",
      text: "It will read new messages, write as you, and can link or remove your devices. Only "
        + "continue if you are setting up this device now. The name is what the device calls "
        + "itself."
    ) {
      Button {
        Task { await askAndLink() }
      } label: {
        Text("Link").frame(maxWidth: .infinity)
      }
      .buttonStyle(.borderedProminent)
      .disabled(isConfirming)
    }
  }

  private func askAndLink() async {
    isConfirming = true
    defer { isConfirming = false }
    await flow.confirm {
      try await vault.authorizeDestructiveAction(reason: "Link a new device to Pigeon")
    }
  }

  private func linked(_ name: String) -> some View {
    LinkStepLayout(
      problem: flow.problem, systemImage: "checkmark.circle.fill", title: "Linked",
      text: flow.side == .new
        ? "Your contacts come to this device now. New messages arrive on all your devices."
        : "“\(name)” gets your contacts and new messages. Your contacts see that you added a "
          + "device. If it asks for your old messages, Pigeon tells you here."
    ) {
      Button(action: onDone) {
        Text(flow.side == .new ? "Continue" : "Done").frame(maxWidth: .infinity)
      }
      .buttonStyle(.borderedProminent)
    }
  }
}

struct LinkStepLayout<Actions: View>: View {
  let problem: LinkFlow.Problem?
  let systemImage: String
  let title: String
  let text: String
  @ViewBuilder let actions: Actions

  var body: some View {
    ScrollView {
      VStack(spacing: 20) {
        Image(systemName: systemImage)
          .font(.system(size: 56))
          .foregroundStyle(.tint)
          .accessibilityHidden(true)
        Text(title).font(.title2.bold())
        Text(text).font(.callout).foregroundStyle(.secondary)
        VStack(spacing: 16) {
          if let problem { ProblemText(problem.text) }
          actions
        }
      }
      .multilineTextAlignment(.center)
      .frame(maxWidth: 480)
      .padding(24)
      .frame(maxWidth: .infinity)
    }
    .defaultScrollAnchor(.center, for: .alignment)
    .scrollBounceBehavior(.basedOnSize)
  }
}

extension LinkFlow.Problem {
  var text: String {
    switch self {
    case .refused(let message): message.prefix(1).uppercased() + message.dropFirst() + "."
    case .notConfirmed: "Use Face ID or your passcode to link a device. Nothing changed."
    case .failed: "Pigeon could not link the devices. Start again on both."
    case .notCanceled:
      "Pigeon could not cancel, so the other device may still link this one. Try again."
    }
  }
}
