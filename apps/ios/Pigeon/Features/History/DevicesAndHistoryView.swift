import PigeonClientSDK
import SwiftUI

/// Opens Menu > Devices and history. It is a value because SwiftUI puts a page
/// that a value opens below one that a view opened.
struct DevicesAndHistoryPage: Hashable {}

/// Menu > Devices and history. A build without iCloud has only the devices.
struct DevicesAndHistoryView: View {
  @Environment(SessionManager.self) private var session

  var body: some View {
    Group {
      if let history = session.cloudHistory {
        CloudHistoryList(history: history)
      } else {
        List {
          OwnDevicesSection()
          OldMessagesSection()
        }
      }
    }
    .navigationTitle("Devices and history")
    .navigationBarTitleDisplayMode(.inline)
  }
}

private struct CloudHistoryList: View {
  @Environment(SessionManager.self) private var session
  let history: CloudHistory

  @State private var asksToTurnOn = false
  @State private var asksToTurnOff = false
  @State private var asksToDelete = false

  var body: some View {
    List {
      if session.linksDevices {
        OwnDevicesSection()
        OldMessagesSection()
      }
      switchSection
      if history.mode == .on {
        syncSection
        recoverySection
      }
      if history.mode == .off, history.settings.mayHoldCopy { leftCopySection }
    }
    .alert("Keep history in iCloud?", isPresented: $asksToTurnOn) {
      Button("Turn On") { Task { await history.turnOn() } }
      Button("Cancel", role: .cancel) {}
    } message: {
      Text(CloudHistory.sizeWarning(files: session.historyFileSize, freeBytes: history.freeBytes()))
    }
    .confirmationDialog(
      "Turn off iCloud history?", isPresented: $asksToTurnOff, titleVisibility: .visible
    ) {
      Button("Stop Syncing") { history.stopSyncing() }
      Button("Delete from iCloud", role: .destructive) { asksToDelete = true }
      Button("Cancel", role: .cancel) {}
    } message: {
      Text(
        "Your messages stay on this iPhone either way. Stop syncing leaves the copy in iCloud "
          + "for your other devices.")
    }
    .alert("Delete your history from iCloud?", isPresented: $asksToDelete) {
      Button("Delete", role: .destructive) { Task { await history.deleteCopy() } }
      Button("Cancel", role: .cancel) {}
    } message: {
      Text(
        "This deletes it for all of your devices, and your recovery key stops working. Each "
          + "device keeps the messages it has. Photos and files that none of them has opened "
          + "are gone.")
    }
  }

  private var switchSection: some View {
    Section {
      Text(CloudHistory.whatItDoes)
        .font(.subheadline)
        .foregroundStyle(.secondary)
      if history.mode == .deleting {
        DeletingRow(history: history)
      } else {
        Toggle(isOn: isOn) {
          Label("Keep history in iCloud", systemImage: "icloud")
        }
      }
      if history.mode != .on, let problem = history.problem { ProblemText(problem.text) }
    } header: {
      Text("iCloud")
    } footer: {
      if history.mode == .off {
        Text(
          "Pigeon has no other backup. Without iCloud, your messages are only on this iPhone, "
            + "and they are gone if you lose it.")
      } else if history.mode == .deleting {
        Text(
          "If you stop now, part of the copy may stay in iCloud, and your recovery key may no "
            + "longer work.")
      }
    }
  }

  private var syncSection: some View {
    Section {
      if let problem = history.problem { HistoryProblemRow(history: history, problem: problem) }
      if let files = history.files { FileProgressRow(files: files) }
      if !history.skippedFiles.isEmpty {
        ProblemText(
          "\(history.skippedFiles.count) photos or files could not be copied to iCloud.")
      }
      LabeledContent("Last synced") {
        if history.isSyncing {
          ProgressView().accessibilityLabel("Syncing")
        } else if let date = history.settings.lastSynced {
          Text(date, format: .relative(presentation: .named))
        } else {
          Text("Never")
        }
      }
    }
  }

  private var recoverySection: some View {
    Section {
      NavigationLink {
        RecoveryKeyView(history: history)
      } label: {
        LabeledContent {
          Text(history.recovery?.phase == .on ? "On" : "Off")
        } label: {
          Label("Recovery key", systemImage: "key")
        }
      }
    } footer: {
      Text("Write it down to get your messages back if you lose all your devices.")
    }
  }

  private var leftCopySection: some View {
    Section {
      Button("Delete from iCloud", role: .destructive) { asksToDelete = true }
    } footer: {
      Text("Your history may still be in iCloud, for your other devices.")
    }
  }

  private var isOn: Binding<Bool> {
    Binding(
      get: { history.mode == .on },
      set: { wanted in
        if wanted { asksToTurnOn = true } else { asksToTurnOff = true }
      })
  }
}

/// A state that waits for the user offers what they can choose.
private struct HistoryProblemRow: View {
  let history: CloudHistory
  let problem: CloudHistory.Problem

  var body: some View {
    ProblemText(problem.text)
    switch problem {
    case .otherAccount: choice("Copy History There")
    case .erased: choice("Upload Again")
    case .failed, .full, .phoneFull:
      Button("Try Again") { Task { await history.sync() } }
        .disabled(history.isSyncing)
    case .waitingForKeys:
      NavigationLink("Use My Recovery Key") { RestoreWithKeyView(history: history) }
    case .signedOut, .copyInOtherAccount, .connectionsOff, .notDeletedYet, .settingNotRead,
      .settingNotSaved:
      EmptyView()
    }
  }

  @ViewBuilder
  private func choice(_ title: String) -> some View {
    Button(title) { Task { await history.uploadAgain() } }
    Button("Turn Off") { history.stopSyncing() }
  }
}

private struct DeletingRow: View {
  let history: CloudHistory

  var body: some View {
    HStack {
      Label("Deleting from iCloud…", systemImage: "icloud")
      Spacer()
      ProgressView()
    }
    Button("Stop Deleting") { history.stopSyncing() }
  }
}

private struct FileProgressRow: View {
  let files: CloudHistory.FileProgress

  var body: some View {
    ProgressView(value: Double(files.done), total: Double(max(files.total, 1))) {
      Text("Photos and files")
    } currentValueLabel: {
      Text("\(files.done) of \(files.total)").monospacedDigit()
    }
  }
}

struct ProblemText: View {
  let text: String

  init(_ text: String) { self.text = text }

  var body: some View {
    Label {
      Text(text)
    } icon: {
      Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange)
    }
    .font(.subheadline)
  }
}
