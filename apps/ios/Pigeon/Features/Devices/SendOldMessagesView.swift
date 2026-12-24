import PigeonClientSDK
import SwiftUI

/// Asks whether to send old messages to another of the user's devices.
struct SendOldMessagesView: View {
  @Environment(SessionManager.self) private var session
  @Environment(Vault.self) private var vault
  @Environment(\.dismiss) private var dismiss
  let device: String

  @State private var isApproving = false
  @State private var error: String?

  private var approval: DeviceApproval? {
    session.oldMessages.approvals.first { $0.device == device }
  }
  private var transfer: HistoryTransfer? { session.oldMessages.transfer(.sending, with: device) }
  private var ownDevice: OwnDevice? {
    session.otherOwnDevices.first { $0.id.hexEncoded == device }
  }

  var body: some View {
    List {
      if let approval {
        question(approval)
        answers(approval.code)
        notMineSection
      } else if let transfer {
        progress(transfer)
      } else {
        Text("This device no longer asks for your old messages.")
      }
    }
    .navigationTitle("Old messages")
    .navigationBarTitleDisplayMode(.inline)
  }

  private func question(_ approval: DeviceApproval) -> some View {
    Section {
      VStack(alignment: .leading, spacing: 8) {
        Text("Send old messages to “\(approval.shownName)”?").font(.headline)
        Text("\(approval.shownModel), asked \(approval.shownDate)")
          .font(.subheadline)
          .foregroundStyle(.secondary)
      }
      if let code = approval.code {
        Text("Approve only if this code is on its screen:")
        DeviceCodeText(code: code)
      } else {
        HStack(spacing: 12) {
          ProgressView()
          Text("Waiting for its code. This takes a minute or two while both devices are open.")
        }
      }
    } footer: {
      Text(
        "The name and model are what the device calls itself. It gets up to 256 MB, the newest "
          + "messages first, and nothing from ephemeral chats. Photos and files come only if a "
          + "relay still has them, which is up to 30 days.")
    }
  }

  private func answers(_ code: String?) -> some View {
    Section {
      if let code {
        Button("Approve") { Task { await approve(code) } }
          .disabled(isApproving)
      }
      Button("Not Now", action: decline)
    } footer: {
      if let error { Text(error).foregroundStyle(.red) }
    }
  }

  @ViewBuilder
  private var notMineSection: some View {
    if let ownDevice {
      Section {
        NavigationLink(value: ownDevice) { Text("Not Mine").foregroundStyle(.red) }
      } footer: {
        Text("Shows how to remove the device. Until then it reads your new messages.")
      }
    }
  }

  private func progress(_ transfer: HistoryTransfer) -> some View {
    Section {
      TransferRow(transfer: transfer)
      Button("Done") { dismiss() }
      if !transfer.isFinished { Button("Stop Sending", role: .destructive, action: decline) }
    } footer: {
      if let error {
        Text(error).foregroundStyle(.red)
      } else if !transfer.isFinished {
        Text("Keep Pigeon open on both devices until it is done.")
      }
    }
  }

  private func decline() {
    if session.declineOldMessages(for: device) {
      dismiss()
    } else {
      error = "Pigeon could not save your answer. Try again."
    }
  }

  private func approve(_ code: String) async {
    isApproving = true
    defer { isApproving = false }
    error = nil
    do {
      try await vault.authorizeDestructiveAction(reason: "Send your old messages to a device")
    } catch {
      self.error = "Use Face ID or your passcode to approve. Nothing was sent."
      return
    }
    if !session.approveOldMessages(for: device, code: code) {
      error = "Nothing was sent. The code may have changed, so compare it again."
    }
  }
}

/// A code that the user compares with the one on another device.
struct DeviceCodeText: View {
  let code: String

  var body: some View {
    Text(code)
      .font(.title.monospacedDigit().bold())
      .minimumScaleFactor(0.5)
      .lineLimit(1)
      .frame(maxWidth: .infinity)
      .accessibilityLabel(code.map(String.init).joined(separator: " "))
  }
}

struct TransferRow: View {
  let transfer: HistoryTransfer

  var body: some View {
    HStack(spacing: 12) {
      if transfer.isFinished {
        Image(systemName: "checkmark.circle.fill").foregroundStyle(.tint)
      } else {
        ProgressView()
      }
      Text(text)
    }
    .accessibilityElement(children: .combine)
  }

  private var text: String {
    let count =
      "\(transfer.messages.formatted()) \(transfer.messages == 1 ? "message" : "messages")"
    switch (transfer.direction, transfer.isFinished) {
    case (.sending, false): return "Sending old messages: \(count) so far"
    case (.sending, true): return "Old messages sent: \(count)"
    case (.receiving, false): return "Getting old messages: \(count) so far"
    case (.receiving, true): return "Old messages are here: \(count)"
    }
  }
}

extension DeviceApproval {
  var shownName: String { name.isEmpty ? "Unnamed device" : DisplayName.sanitize(name) }
  var shownModel: String { model.isEmpty ? "Unknown model" : DisplayName.sanitize(model) }
  var shownDate: String {
    Date(unixMilliseconds: askedAtMs).formatted(date: .abbreviated, time: .shortened)
  }
}
