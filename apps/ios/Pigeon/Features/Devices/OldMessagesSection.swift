import PigeonClientSDK
import SwiftUI

/// Old messages between the user's devices, in Menu > Devices and history.
struct OldMessagesSection: View {
  @Environment(SessionManager.self) private var session
  @State private var couldNotAsk = false

  private var old: OldMessages { session.oldMessages }

  var body: some View {
    if session.canAskForOldMessages || !old.approvals.isEmpty || !old.transfers.isEmpty {
      Section {
        ForEach(old.approvals, id: \.device) { approval in
          NavigationLink(value: OldMessagesRequest(device: approval.device)) {
            VStack(alignment: .leading, spacing: 2) {
              Text("Send them to “\(approval.shownName)”?")
              Text(approval.status.text).font(.subheadline).foregroundStyle(.secondary)
            }
          }
        }
        ForEach(old.transfers, id: \.self) { TransferRow(transfer: $0) }
        OldMessageCodes()
        if session.canAskForOldMessages, old.codes.isEmpty {
          Button("Get Them from Another Device") { couldNotAsk = !session.askForOldMessages() }
        }
        if couldNotAsk { ProblemText("Pigeon could not ask. Try again.") }
      } header: {
        Text("Old messages")
      }
    }
  }
}

/// The code of each device this one asked, for the user to compare.
struct OldMessageCodes: View {
  @Environment(SessionManager.self) private var session

  private var waiting: [HistoryCode] {
    let old = session.oldMessages
    return old.codes.filter { old.transfer(.receiving, with: $0.device) == nil }
  }

  var body: some View {
    ForEach(waiting, id: \.device) { OldMessageCode(code: $0) }
  }
}

private struct OldMessageCode: View {
  let code: HistoryCode

  var body: some View {
    VStack(spacing: 8) {
      Text("On “\(code.name)”, approve only if it shows this code:")
        .font(.subheadline)
        .multilineTextAlignment(.center)
      if let digits = code.code {
        DeviceCodeText(code: digits)
      } else {
        ProgressView()
        Text("The code comes a minute or two after you open Pigeon there.")
          .font(.footnote)
          .foregroundStyle(.secondary)
          .multilineTextAlignment(.center)
      }
    }
    .frame(maxWidth: .infinity)
  }
}

/// Above the chat list, until the user answers.
struct OldMessagesBanner: View {
  let approval: DeviceApproval

  var body: some View {
    NavigationLink(value: OldMessagesRequest(device: approval.device)) {
      BannerLabel(
        systemImage: "clock.arrow.circlepath", tint: .accentColor,
        title: "“\(approval.shownName)” asks for your old messages",
        text: "Compare the codes, then decide.")
    }
    .buttonStyle(.plain)
  }
}

struct OldMessagesRequest: Hashable {
  let device: String
}

extension View {
  /// Belongs on the first page of a stack. The row that opened one of these
  /// pages can go away while the page still has something to say.
  func opensOwnDevices() -> some View {
    navigationDestination(for: DevicesAndHistoryPage.self) { _ in DevicesAndHistoryView() }
      .navigationDestination(for: OwnDevice.self) { OwnDeviceView(device: $0) }
      .navigationDestination(for: OldMessagesRequest.self) { request in
        SendOldMessagesView(device: request.device)
      }
  }
}

private extension ApprovalStatus {
  var text: String {
    switch self {
    case .waiting: "Waiting for your answer"
    case .notNow: "You said not now"
    case .answeredElsewhere: "Answered on another of your devices"
    }
  }
}
